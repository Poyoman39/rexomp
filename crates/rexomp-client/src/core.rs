//! The client side of the core's lifecycle: is it up, start it (never awaited), stop it (§5.1).

use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use rexomp_domain::clock::Clock;
use rexomp_domain::update::parse_version;
use rexomp_exec::{Detached, Process};
use rexomp_store::StoreError;
use rexomp_store::clock::Millis;
use rexomp_store::paths::{STATE_ENV, StateDir};
use rexomp_store::status::{CoreStatus, SpawnStamp};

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
pub enum Started {
    AlreadyRunning(u32),
    Spawned(u32),
    /// A start was attempted recently; the next is allowed after the backoff.
    Throttled,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stopped {
    Stopped(u32),
    NotRunning,
    /// SIGTERM was sent but the core had not exited by the deadline.
    StillRunning(u32),
}

/// Set for the commands of a sandboxed Codex: the socket of the runner that works for them outside
/// the sandbox and keeps the core up.
pub const RELAY_ENV: &str = "REXOMP_RELAY";

pub struct CoreProcess;

impl CoreProcess {
    const FIRST_BACKOFF_MS: u64 = 5_000;
    const MAX_BACKOFF_MS: u64 = 5 * 60_000;

    /// The live leader's pid, from `core.lock`.
    pub fn running(dir: &StateDir) -> Option<u32> {
        CoreStatus::leader_pid(dir).filter(|pid| Process::alive(*pid))
    }

    /// Starts a core in the background when none runs, at most once per backoff. Never waits for it.
    pub fn autostart(dir: &StateDir, exe: &Path, clock: &dyn Clock) -> Result<Started, CoreError> {
        if let Some(pid) = Self::running(dir) {
            return Ok(Started::AlreadyRunning(pid));
        }
        if std::env::var_os(RELAY_ENV).is_some() {
            return Ok(Started::Throttled);
        }
        let now = clock.millis();
        let previous = SpawnStamp::read(dir);
        if !Self::spawn_due(previous, now) {
            return Ok(Started::Throttled);
        }
        dir.create()?;
        let attempts = previous.map_or(0, |stamp| stamp.attempts).saturating_add(1);
        SpawnStamp { at: now, attempts }.write(dir)?;
        // The core hosts the project's plugins: it needs the project, and its cwd is the state.
        let root = std::env::current_dir()
            .ok()
            .and_then(|cwd| rexomp_store::paths::Project::root(&cwd))
            .or_else(|| std::env::var_os("REXOMP_ROOT_PATH").map(Into::into))
            .unwrap_or_default();
        let pid = Detached::spawn(
            exe,
            ["core", "run"],
            &[
                (STATE_ENV, dir.path().as_os_str()),
                ("REXOMP_ROOT_PATH", root.as_os_str()),
            ],
            dir.path(),
            &dir.core_log(),
        )
        .map_err(|source| CoreError::Io {
            what: "starting the core",
            source,
        })?;
        Ok(Started::Spawned(pid))
    }

    /// Whether a new start is allowed: 5 s after the last one, doubling with each start that
    /// did not stay up, up to 5 min (§12.1). A core that starts and drains clears the stamp.
    pub fn spawn_due(stamp: Option<SpawnStamp>, now_ms: u64) -> bool {
        let Some(stamp) = stamp else {
            return true;
        };
        let doublings = stamp.attempts.saturating_sub(1).min(16);
        let backoff = (Self::FIRST_BACKOFF_MS << doublings).min(Self::MAX_BACKOFF_MS);
        now_ms >= stamp.at.saturating_add(backoff)
    }

    /// Sends SIGTERM and waits up to `deadline` for the core to exit.
    pub fn stop(dir: &StateDir, deadline: Duration) -> Result<Stopped, CoreError> {
        let Some(pid) = Self::running(dir) else {
            return Ok(Stopped::NotRunning);
        };
        Process::signal(pid, libc::SIGTERM).map_err(|source| CoreError::Io {
            what: "stopping the core",
            source,
        })?;
        let start = Instant::now();
        while Process::alive(pid) {
            if start.elapsed() >= deadline {
                return Ok(Stopped::StillRunning(pid));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(Stopped::Stopped(pid))
    }

    /// The binary to run `core run` with: `$REXOMP_BIN` when set (§4.3), else this executable.
    pub fn binary() -> io::Result<std::path::PathBuf> {
        match std::env::var_os("REXOMP_BIN").filter(|bin| !bin.is_empty()) {
            Some(bin) => Ok(bin.into()),
            None => std::env::current_exe(),
        }
    }

    pub fn is_older(protocol_major: u32, core_version: &str) -> bool {
        protocol_major < rexomp_proto::rpc::Version::CURRENT.major
            || (protocol_major == rexomp_proto::rpc::Version::CURRENT.major
                && parse_version(core_version)
                    .zip(parse_version(env!("CARGO_PKG_VERSION")))
                    .is_some_and(|(core, ours)| core < ours))
    }
}

#[cfg(test)]
mod tests {
    use rexomp_store::status::SpawnStamp;

    use super::CoreProcess;

    #[test]
    fn starts_are_spaced_by_a_doubling_backoff_capped_at_five_minutes() {
        assert!(CoreProcess::spawn_due(None, 0));
        let first = SpawnStamp {
            at: 1_000,
            attempts: 1,
        };
        assert!(!CoreProcess::spawn_due(Some(first), 5_999));
        assert!(CoreProcess::spawn_due(Some(first), 6_000));
        let third = SpawnStamp {
            at: 1_000,
            attempts: 3,
        };
        assert!(!CoreProcess::spawn_due(Some(third), 20_999));
        assert!(CoreProcess::spawn_due(Some(third), 21_000));
        let many = SpawnStamp {
            at: 0,
            attempts: 40,
        };
        assert!(CoreProcess::spawn_due(Some(many), 300_000));
    }

    #[test]
    fn a_core_is_older_by_protocol_major_or_by_build_version() {
        let major = rexomp_proto::rpc::Version::CURRENT.major;
        let ours = env!("CARGO_PKG_VERSION");
        assert!(!CoreProcess::is_older(major, ours));
        assert!(CoreProcess::is_older(major, "0.0.1"));
        assert!(CoreProcess::is_older(major, &format!("{ours}-rc.1")));
        assert!(!CoreProcess::is_older(major, "999.0.0"));
        assert!(!CoreProcess::is_older(major + 1, "0.0.1"));
        assert!(!CoreProcess::is_older(major, "dev"));
        assert!(
            major
                .checked_sub(1)
                .is_none_or(|old| CoreProcess::is_older(old, ours))
        );
    }
}
