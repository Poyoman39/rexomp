//! Minimal core of phase 1: leader lock and the intent apply loop (§5.1, §10.8, §21.2).

use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use notify::{RecursiveMode, Watcher};
use rexomp_domain::clock::Clock;
use rexomp_store::StoreError;
use rexomp_store::apply::Applier;
use rexomp_store::paths::StateDir;
use rexomp_store::status::SpawnStamp;

/// Backstop for a missed fs event (P5).
const SWEEP: Duration = Duration::from_secs(15);
/// No live-session tracking yet (phase 4): exit after this long with nothing applied.
const IDLE_EXIT: Duration = Duration::from_secs(10 * 60);
const MAX_ERROR_BACKOFF: Duration = Duration::from_secs(60);

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("{what}: {source}")]
    Io {
        what: &'static str,
        source: io::Error,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Exit {
    /// Another core holds the lock; this one exits 0 silently.
    Lost,
    Stopped,
    Idle,
}

/// Held for the core's lifetime; the kernel releases it on death. It elects, it never guards state.
pub struct Leader {
    file: File,
}

impl Leader {
    pub fn try_acquire(dir: &StateDir) -> Result<Option<Leader>, CoreError> {
        dir.create()?;
        let io = |source| CoreError::Io {
            what: "core.lock",
            source,
        };
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(dir.core_lock())
            .map_err(io)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => return Ok(None),
            Err(std::fs::TryLockError::Error(error)) => return Err(io(error)),
        }
        file.set_len(0).map_err(io)?;
        file.seek(SeekFrom::Start(0)).map_err(io)?;
        writeln!(file, "{}", std::process::id()).map_err(io)?;
        Ok(Some(Leader { file }))
    }
}

impl Drop for Leader {
    fn drop(&mut self) {
        let _ = self.file.set_len(0);
    }
}

enum Event {
    Changed,
    Stop,
}

pub struct Core;

impl Core {
    /// Runs in the foreground until stopped (SIGTERM, SIGINT, SIGHUP) or idle. A loser of the
    /// election returns [`Exit::Lost`] at once, before touching anything else; the winner calls
    /// `on_leader` first.
    pub fn run(
        dir: &StateDir,
        clock: &dyn Clock,
        on_leader: impl FnOnce(),
    ) -> Result<Exit, CoreError> {
        let Some(_leader) = Leader::try_acquire(dir)? else {
            return Ok(Exit::Lost);
        };
        on_leader();
        tracing::info!(pid = std::process::id(), dir = %dir.path().display(), "core started");
        let (events, inbox) = mpsc::channel();

        let watcher_events = events.clone();
        let mut watcher = notify::recommended_watcher(move |_| {
            let _ = watcher_events.send(Event::Changed);
        })
        .and_then(|mut watcher| {
            watcher.watch(&dir.intents(), RecursiveMode::NonRecursive)?;
            Ok(watcher)
        });
        if let Err(error) = &watcher {
            tracing::warn!("no file watch on intents/, relying on the {SWEEP:?} sweep: {error}");
        }

        let mut signals = signal_hook::iterator::Signals::new([
            signal_hook::consts::SIGTERM,
            signal_hook::consts::SIGINT,
            signal_hook::consts::SIGHUP,
        ])
        .map_err(|source| CoreError::Io {
            what: "signal handlers",
            source,
        })?;
        let signal_handle = signals.handle();
        std::thread::spawn(move || {
            if signals.forever().next().is_some() {
                let _ = events.send(Event::Stop);
            }
        });

        let exit = Self::serve(dir, clock, &inbox);
        signal_handle.close();
        if let Ok(watcher) = watcher.as_mut() {
            let _ = watcher.unwatch(&dir.intents());
        }
        tracing::info!(?exit, "core exiting");
        Ok(exit)
    }

    fn serve(dir: &StateDir, clock: &dyn Clock, inbox: &mpsc::Receiver<Event>) -> Exit {
        let mut applier: Option<Applier> = None;
        let mut started = false;
        let mut backoff = Duration::ZERO;
        let mut last_activity = Instant::now();
        let mut blocked: Option<String> = None;
        loop {
            match Self::drain(dir, clock, &mut applier) {
                Ok(drained) => {
                    backoff = Duration::ZERO;
                    if drained.changed + drained.unchanged + drained.rejected + drained.duplicates
                        > 0
                    {
                        last_activity = Instant::now();
                        tracing::info!(
                            changed = drained.changed,
                            unchanged = drained.unchanged,
                            rejected = drained.rejected,
                            duplicates = drained.duplicates,
                            "applied intents"
                        );
                    }
                    if drained.blocked != blocked {
                        if let Some(reason) = &drained.blocked {
                            tracing::error!("not applying intents: {reason}");
                        }
                        blocked = drained.blocked;
                    }
                    if !started {
                        started = true;
                        if let Err(error) = SpawnStamp::clear(dir) {
                            tracing::warn!("{error}");
                        }
                    }
                }
                Err(error) => {
                    // The applier may be ahead of disk after a failed step: reopen from disk.
                    applier = None;
                    backoff = (backoff * 2).clamp(Duration::from_secs(1), MAX_ERROR_BACKOFF);
                    tracing::error!("applying intents failed, retrying in {backoff:?}: {error}");
                }
            }
            let wait = if backoff.is_zero() { SWEEP } else { backoff };
            match inbox.recv_timeout(wait) {
                Ok(Event::Stop) => return Exit::Stopped,
                Ok(Event::Changed) => {
                    while let Ok(event) = inbox.try_recv() {
                        if let Event::Stop = event {
                            return Exit::Stopped;
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    if last_activity.elapsed() >= IDLE_EXIT {
                        return Exit::Idle;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return Exit::Stopped,
            }
        }
    }

    fn drain<'c>(
        dir: &StateDir,
        clock: &'c dyn Clock,
        applier: &mut Option<Applier<'c>>,
    ) -> Result<rexomp_store::apply::Drained, StoreError> {
        let current = match applier {
            Some(current) => current,
            None => applier.insert(Applier::open(dir, clock, &rexomp_memory::Kit)?),
        };
        current.drain()
    }
}

#[cfg(test)]
mod tests {
    use rexomp_store::paths::StateDir;
    use rexomp_store::status::CoreStatus;

    use super::Leader;

    #[test]
    fn only_one_leader_at_a_time_and_the_lock_names_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        let leader = Leader::try_acquire(&dir).unwrap();
        assert!(leader.is_some());
        assert!(Leader::try_acquire(&dir).unwrap().is_none());
        assert_eq!(CoreStatus::leader_pid(&dir), Some(std::process::id()));
        drop(leader);
        assert_eq!(CoreStatus::leader_pid(&dir), None);
        assert!(Leader::try_acquire(&dir).unwrap().is_some());
    }
}
