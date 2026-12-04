//! The core (§4.1, §5, §10.8): leader lock, intent apply loop, socket, notifications, the inbox
//! notifier and recovery, and Rex's events. One event loop; slow work runs on its own threads.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Child;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, UNIX_EPOCH};

use notify::{RecursiveMode, Watcher};
use rexomp_domain::clock::Clock;
use rexomp_domain::memory::MemoryKit;
use rexomp_domain::ops::Op;
use rexomp_domain::ports::Rex;
use rexomp_domain::state::{Doc, RexompTabStatus, State};
use rexomp_exec::Process;
use rexomp_memory::Kit;
use rexomp_proto::rpc::{InboxAvailable, MemoryChanged, StateChanged, notification, topic};
use rexomp_rex::RexCli;
use rexomp_rex::events::{RexEvent, RexEvents};
use rexomp_store::StoreError;
use rexomp_store::apply::{Applier, Drained};
use rexomp_store::clock::Millis;
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;
use rexomp_store::status::SpawnStamp;
use serde_json::json;

use crate::plugins::{Hosting, MakePlugins};
use crate::scheduler::{Scheduler, TriggerSetup};
use crate::server::{Hub, Server, SocketFile};

/// Backstop for a missed fs event (P5).
const SWEEP: Duration = Duration::from_secs(15);
/// With no live master, no subscriber and nothing applied for this long, the core exits.
const IDLE_EXIT: Duration = Duration::from_secs(10 * 60);
/// `inbox.available` reaches the preferred master first, the others this much later (§6.4).
const STAGGER: Duration = Duration::from_secs(2);
const REX_BACKOFF_MAX: Duration = Duration::from_secs(30);
const MAX_ERROR_BACKOFF: Duration = Duration::from_secs(60);
/// How often the core forgets what nobody reads any more, and how old that is.
const HOUSEKEEPING: Duration = Duration::from_secs(24 * 3600);
const RETENTION: Duration = Duration::from_secs(30 * 24 * 3600);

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

pub enum Event {
    /// Something in `intents/` changed.
    Changed,
    /// `intents.kick` or an intent the core queued itself.
    Kick,
    InboxChanged,
    TriggersChanged,
    Rex(RexEvent),
    /// The sweep's look at Rex: every live block of the project's sessions, `None` when a
    /// session could not be listed.
    Swept(Option<BTreeSet<String>>),
    Stop,
}

pub struct Core;

/// `inbox.available` for the masters after the preferred one, due at `at`.
struct Stagger {
    at: Instant,
    masters: Vec<String>,
}

/// One follower of `rex events` per Rex session the project uses.
struct Follower {
    child: Child,
    started: Instant,
    backoff: Duration,
}

impl Core {
    /// Runs in the foreground until stopped (SIGTERM, SIGINT, SIGHUP) or idle. A loser of the
    /// election returns [`Exit::Lost`] at once, before touching anything else; the winner calls
    /// `on_leader` first. `plugins` builds the project's plugins, which the core hosts.
    pub fn run(
        dir: &StateDir,
        clock: &dyn Clock,
        on_leader: impl FnOnce(),
        plugins: Option<Box<MakePlugins>>,
        triggers: Option<TriggerSetup>,
    ) -> Result<Exit, CoreError> {
        let Some(_leader) = Leader::try_acquire(dir)? else {
            return Ok(Exit::Lost);
        };
        on_leader();
        tracing::info!(pid = std::process::id(), dir = %dir.path().display(), "core started");
        let (events, inbox) = mpsc::channel();

        let hub = Arc::new(Hub::default());
        let hosting = Hosting::new(Arc::clone(&hub), dir.clone(), plugins);
        hosting.reload();
        let scheduler =
            triggers.map(|setup| Scheduler::new(setup, dir.clone(), Arc::clone(&hosting)));
        let watcher = Self::watch(dir, &events, scheduler.as_ref().map(Scheduler::root));
        let rex: Arc<dyn Rex + Send + Sync> = Arc::new(RexCli::new(RexCli::DEADLINE));
        let server = Arc::new(Server {
            dir: dir.clone(),
            hub: Arc::clone(&hub),
            events: events.clone(),
            locate: {
                let rex = Arc::clone(&rex);
                Box::new(move |block: &str| {
                    rex.block_inspect(block)
                        .ok()
                        .map(|place| (place.session_id, place.block.window_id))
                })
            },
            plugins: Arc::clone(&hosting),
        });
        let _socket = match Arc::clone(&server).start() {
            Ok(path) => Some(SocketFile(path)),
            Err(error) => {
                tracing::error!("no socket, clients fall back to files: {error}");
                None
            }
        };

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
        let stop = events.clone();
        thread::spawn(move || {
            if signals.forever().next().is_some() {
                let _ = stop.send(Event::Stop);
            }
        });

        let mut looped = Loop {
            dir,
            clock,
            hub: &hub,
            server: &server,
            rex: Arc::clone(&rex),
            events: &events,
            followers: BTreeMap::new(),
            scheduler,
            sweeping: None,
            stagger: None,
        };
        let exit = looped.serve(&inbox);
        signal_handle.close();
        for follower in looped.followers.values_mut() {
            let _ = follower.child.kill();
            let _ = follower.child.wait();
        }
        drop(watcher);
        hosting.shutdown();
        tracing::info!(?exit, "core exiting");
        Ok(exit)
    }

    /// Watches `intents/`, `inbox/new/` and the rexompTabs' inboxes; without a watch the sweep
    /// still catches everything.
    fn watch(
        dir: &StateDir,
        events: &Sender<Event>,
        triggers: Option<&Path>,
    ) -> Option<notify::RecommendedWatcher> {
        let inbox = dir.inbox_new();
        let tabs = Inbox::tabs_root(dir);
        let _ = fs::create_dir_all(&inbox);
        let _ = fs::create_dir_all(&tabs);
        let _ = fs::create_dir_all(dir.intents());
        let triggers = triggers.filter(|path| fs::create_dir_all(path).is_ok());
        let sender = events.clone();
        // FSEvents reports resolved paths (`/private/var/…`), so compare against the resolved dir.
        let inbox_path = fs::canonicalize(&inbox).unwrap_or_else(|_| inbox.clone());
        let tabs_path = fs::canonicalize(&tabs).unwrap_or_else(|_| tabs.clone());
        let triggers_path =
            triggers.map(|path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned()));
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let into = |root: &Path| {
                event
                    .as_ref()
                    .is_ok_and(|event| event.paths.iter().any(|path| path.starts_with(root)))
            };
            let _ = sender.send(if into(&inbox_path) || into(&tabs_path) {
                Event::InboxChanged
            } else if triggers_path.as_deref().is_some_and(into) {
                Event::TriggersChanged
            } else {
                Event::Changed
            });
        })
        .and_then(|mut watcher| {
            watcher.watch(&dir.intents(), RecursiveMode::NonRecursive)?;
            watcher.watch(&inbox, RecursiveMode::NonRecursive)?;
            watcher.watch(&tabs, RecursiveMode::Recursive)?;
            triggers
                .map(|path| watcher.watch(path, RecursiveMode::Recursive))
                .transpose()?;
            Ok(watcher)
        });
        match watcher {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                tracing::warn!("no file watch, relying on the {SWEEP:?} sweep: {error}");
                None
            }
        }
    }

    /// Claimed and held messages in the rexompTabs' inboxes whose block Rex no longer has
    /// (`live`), searched in that tab's transcript (slug → transcript).
    fn recover_tabs(
        dir: &StateDir,
        live: &BTreeSet<String>,
        transcripts: &BTreeMap<String, Option<String>>,
        events: &Sender<Event>,
    ) {
        for slug in Inbox::tabs(dir).unwrap_or_default() {
            let transcript = transcripts.get(&slug).cloned().flatten();
            let target = InboxTarget::Tab(slug);
            for owner in Inbox::owners_in(dir, &target).unwrap_or_default() {
                if live.contains(&owner) {
                    continue;
                }
                let transcript = transcript.as_deref().map(Path::new);
                match Inbox::recover_in(dir, &target, &owner, transcript) {
                    Ok(recovered) if recovered.done + recovered.requeued > 0 => {
                        tracing::info!(?target, block = %owner, done = recovered.done, requeued = recovered.requeued, "recovered a tab's claims");
                        let _ = events.send(Event::InboxChanged);
                    }
                    Ok(_) => {}
                    Err(error) => {
                        tracing::warn!("recovering {owner}'s claims in {target:?}: {error}");
                    }
                }
            }
        }
    }

    /// Claims of the `dead` masters (id → transcript).
    fn recover(dir: &StateDir, dead: &BTreeMap<String, Option<String>>, events: &Sender<Event>) {
        for claimer in Inbox::claimers(dir).unwrap_or_default() {
            let Some(transcript) = dead.get(&claimer) else {
                continue;
            };
            match Inbox::recover(dir, &claimer, transcript.as_deref().map(Path::new)) {
                Ok(recovered) if recovered.done + recovered.requeued > 0 => {
                    tracing::info!(master = %claimer, done = recovered.done, requeued = recovered.requeued, "recovered claims");
                    let _ = events.send(Event::InboxChanged);
                }
                Ok(_) => {}
                Err(error) => tracing::warn!("recovering {claimer}'s claims: {error}"),
            }
        }
    }
}

struct Loop<'a> {
    dir: &'a StateDir,
    clock: &'a dyn Clock,
    hub: &'a Arc<Hub>,
    server: &'a Arc<Server>,
    rex: Arc<dyn Rex + Send + Sync>,
    events: &'a Sender<Event>,
    followers: BTreeMap<String, Follower>,
    scheduler: Option<Scheduler>,
    /// The sweep's thread, while it recovers claims and lists Rex blocks.
    sweeping: Option<JoinHandle<()>>,
    stagger: Option<Stagger>,
}

impl Loop<'_> {
    fn serve(&mut self, inbox: &mpsc::Receiver<Event>) -> Exit {
        let mut applier: Option<Applier> = None;
        let mut started = false;
        let mut backoff = Duration::ZERO;
        let mut last_activity = Instant::now();
        // Sweep at once: claims of masters that died while no core ran, and Rex followers.
        let mut last_sweep = Instant::now()
            .checked_sub(SWEEP)
            .unwrap_or_else(Instant::now);
        let mut last_housekeeping: Option<Instant> = None;
        let mut sessions_dirty = false;
        let mut blocked: Option<String> = None;
        let mut inbox_dirty = true;
        let mut triggers_dirty = false;
        let empty = State::default();
        loop {
            match Self::drain(self.dir, self.clock, &mut applier) {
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
                    sessions_dirty |= drained
                        .docs
                        .iter()
                        .any(|doc| matches!(doc, Doc::RexompTabs | Doc::Masters));
                    if drained.changed > 0
                        && let Some(applier) = &applier
                    {
                        self.notify_changes(&drained.memory, applier.state(), applier.seq());
                    }
                    if drained.blocked != blocked {
                        if let Some(reason) = &drained.blocked {
                            tracing::error!("not applying intents: {reason}");
                        }
                        blocked = drained.blocked;
                    }
                    if !started {
                        started = true;
                        if let Err(error) = SpawnStamp::clear(self.dir) {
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
            let state = applier.as_ref().map_or(&empty, Applier::state);
            if sessions_dirty {
                sessions_dirty = false;
                self.follow(&Self::sessions(state));
            }
            if inbox_dirty {
                inbox_dirty = false;
                self.notify_inbox(state);
            }
            if last_sweep.elapsed() >= SWEEP {
                last_sweep = Instant::now();
                self.sweep(state);
                if last_housekeeping.is_none_or(|at| at.elapsed() >= HOUSEKEEPING) {
                    last_housekeeping = Some(Instant::now());
                    self.housekeep(state);
                }
                self.notify_inbox(state);
                if self.idle(state) && last_activity.elapsed() >= IDLE_EXIT {
                    return Exit::Idle;
                }
            }
            if std::mem::take(&mut triggers_dirty)
                && let Some(scheduler) = self.scheduler.as_mut()
            {
                scheduler.reload();
            }
            let next_poll = self
                .scheduler
                .as_mut()
                .and_then(|scheduler| scheduler.tick(Instant::now(), state.session_started_at()));
            if self
                .stagger
                .as_ref()
                .is_some_and(|stagger| stagger.at <= Instant::now())
            {
                self.notify_staggered();
            }
            let wait = if backoff.is_zero() {
                SWEEP
                    .saturating_sub(last_sweep.elapsed())
                    .max(Duration::from_millis(10))
            } else {
                backoff
            };
            let wait = next_poll.map_or(wait, |next| wait.min(next.max(Duration::from_millis(10))));
            let wait = self.stagger.as_ref().map_or(wait, |stagger| {
                wait.min(stagger.at.saturating_duration_since(Instant::now()))
            });
            let first = match inbox.recv_timeout(wait) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Exit::Stopped,
            };
            for event in std::iter::once(first).chain(inbox.try_iter()) {
                match event {
                    Event::Stop => return Exit::Stopped,
                    Event::Changed | Event::Kick => {}
                    Event::InboxChanged => inbox_dirty = true,
                    Event::TriggersChanged => triggers_dirty = true,
                    Event::Rex(event) => self.on_rex(event, state),
                    Event::Swept(Some(live)) => self.closed(state, |block| !live.contains(block)),
                    Event::Swept(None) => {}
                }
            }
        }
    }

    fn drain<'c>(
        dir: &StateDir,
        clock: &'c dyn Clock,
        applier: &mut Option<Applier<'c>>,
    ) -> Result<Drained, StoreError> {
        let current = match applier {
            Some(current) => current,
            None => applier.insert(Applier::open(dir, clock, &Kit)?),
        };
        current.drain()
    }

    /// `state.changed` per topic, and `memory.changed` per file.
    fn notify_changes(&self, memory: &[String], after: &State, rev: u64) {
        self.hub.broadcast(
            topic::STATE,
            notification::STATE_CHANGED,
            json!(StateChanged {
                topic: topic::STATE.to_owned(),
                rev,
            }),
        );
        for path in memory {
            let rev = after
                .memory
                .get(path)
                .map_or_else(|| Kit::REV_NONE.to_owned(), |content| Kit.rev(content));
            self.server.plugins.memory_changed(path, &rev);
            self.hub.broadcast(
                topic::MEMORY,
                notification::MEMORY_CHANGED,
                json!(MemoryChanged {
                    path: path.clone(),
                    rev,
                }),
            );
        }
    }

    /// Masters with a live subscription, most recently active first (§5.4).
    fn preferred(&self, state: &State) -> Vec<String> {
        let mut masters = self.hub.masters();
        let active = |id: &String| {
            state
                .masters
                .iter()
                .find(|m| &m.id == id)
                .map_or(0, |m| m.last_active_at)
        };
        masters.sort_by_key(|id| std::cmp::Reverse(active(id)));
        masters
    }

    /// `inbox.available` to the preferred master now, to the others after the stagger, and to
    /// each rexompTab with messages waiting in its own inbox.
    fn notify_inbox(&mut self, state: &State) {
        self.notify_tabs();
        let count = Inbox::pending(self.dir).map_or(0, |ids| ids.len());
        if count == 0 {
            return;
        }
        let masters = self.preferred(state);
        let Some((first, rest)) = masters.split_first() else {
            return;
        };
        self.hub.send_to_master(
            first,
            notification::INBOX_AVAILABLE,
            json!(InboxAvailable { count, tab: None }),
        );
        if rest.is_empty() {
            return;
        }
        let at = self
            .stagger
            .as_ref()
            .map_or_else(|| Instant::now() + STAGGER, |stagger| stagger.at);
        self.stagger = Some(Stagger {
            at,
            masters: rest.to_vec(),
        });
    }

    /// A rexompTab's inbox has one reader, its own agent: no preference, no stagger.
    fn notify_tabs(&self) {
        for slug in Inbox::tabs(self.dir).unwrap_or_default() {
            let target = InboxTarget::Tab(slug.clone());
            let count = Inbox::pending_in(self.dir, &target).map_or(0, |ids| ids.len());
            if count > 0 {
                let params = json!(InboxAvailable {
                    count,
                    tab: Some(slug.clone()),
                });
                self.hub
                    .send_to_tab(&slug, notification::INBOX_AVAILABLE, params);
            }
        }
    }

    /// The staggered `inbox.available`, unless the preferred master took everything meanwhile.
    fn notify_staggered(&mut self) {
        let Some(stagger) = self.stagger.take() else {
            return;
        };
        let count = Inbox::pending(self.dir).map_or(0, |ids| ids.len());
        if count == 0 {
            return;
        }
        let params = json!(InboxAvailable { count, tab: None });
        for master in &stagger.masters {
            self.hub
                .send_to_master(master, notification::INBOX_AVAILABLE, params.clone());
        }
    }

    /// Rex followers here; claims of dead masters (§6.4 step 5) and panes Rex no longer has on a
    /// thread, which reports the live blocks back as [`Event::Swept`].
    fn sweep(&mut self, state: &State) {
        let sessions = Self::sessions(state);
        self.follow(&sessions);
        if self
            .sweeping
            .as_ref()
            .is_some_and(|sweeping| !sweeping.is_finished())
        {
            return;
        }
        let dead: BTreeMap<String, Option<String>> = state
            .masters
            .iter()
            .filter(|master| !master.pid.is_some_and(Process::alive))
            .map(|master| (master.id.clone(), master.omp_session_file.clone()))
            .collect();
        let transcripts: BTreeMap<String, Option<String>> = state
            .rexomp_tabs
            .iter()
            .map(|tab| (tab.slug.clone(), tab.omp_session_file.clone()))
            .collect();
        let (dir, rex, events) = (self.dir.clone(), Arc::clone(&self.rex), self.events.clone());
        self.sweeping = Some(thread::spawn(move || {
            Core::recover(&dir, &dead, &events);
            if sessions.is_empty() {
                Core::recover_tabs(&dir, &BTreeSet::new(), &transcripts, &events);
                return;
            }
            let live = sessions
                .iter()
                .try_fold(BTreeSet::new(), |mut live, session| {
                    live.extend(rex.block_ls(session).ok()?.into_iter().map(|b| b.block_id));
                    Some(live)
                });
            if let Some(live) = &live {
                Core::recover_tabs(&dir, live, &transcripts, &events);
            }
            let _ = events.send(Event::Swept(live));
        }));
    }

    /// Forgets what nobody reads any more: old wrapped rexompTabs, delivered messages, and the
    /// inboxes of rexompTabs no longer in the state.
    fn housekeep(&self, state: &State) {
        let cutoff = self
            .clock
            .now()
            .checked_sub(RETENTION)
            .unwrap_or(UNIX_EPOCH);
        let wrapped_before = self
            .clock
            .millis()
            .saturating_sub(u64::try_from(RETENTION.as_millis()).unwrap_or(u64::MAX));
        if state.rexomp_tabs.iter().any(|tab| {
            tab.status == RexompTabStatus::Wrapped
                && tab.wrapped_at.is_some_and(|at| at < wrapped_before)
        }) {
            self.server.queue(Op::RexompTabsPruned { wrapped_before });
        }
        match Inbox::prune_done(self.dir, cutoff) {
            Ok(0) => {}
            Ok(pruned) => tracing::info!(pruned, "pruned delivered inbox messages"),
            Err(error) => tracing::warn!("pruning delivered inbox messages: {error}"),
        }
        let known = |slug: &str| state.rexomp_tabs.iter().any(|tab| tab.slug == slug);
        match Inbox::prune_tabs(self.dir, cutoff, known) {
            Ok(0) => {}
            Ok(pruned) => tracing::info!(pruned, "pruned the inboxes of forgotten rexompTabs"),
            Err(error) => tracing::warn!("pruning rexompTab inboxes: {error}"),
        }
    }

    /// Rex sessions the project uses: active rexompTabs' and live masters'.
    fn sessions(state: &State) -> BTreeSet<String> {
        let rexomp_tabs = state
            .rexomp_tabs
            .iter()
            .filter(|w| w.status != RexompTabStatus::Wrapped)
            .filter_map(|w| w.rex_session.clone());
        let masters = state
            .masters
            .iter()
            .filter(|m| m.pid.is_some_and(Process::alive))
            .map(|m| m.rex_session.clone());
        rexomp_tabs
            .chain(masters)
            .filter(|s| !s.is_empty())
            .collect()
    }

    /// Keeps one `rex events` per session, restarting a stream that ended with a backoff.
    fn follow(&mut self, sessions: &BTreeSet<String>) {
        self.followers.retain(|session, follower| {
            let keep = sessions.contains(session);
            if !keep {
                let _ = follower.child.kill();
                let _ = follower.child.wait();
            }
            keep
        });
        for session in sessions {
            let backoff = match self.followers.get_mut(session) {
                Some(follower) => match follower.child.try_wait() {
                    Ok(None) => continue,
                    _ if follower.started.elapsed() < follower.backoff => continue,
                    _ => (follower.backoff * 2).clamp(Duration::from_secs(1), REX_BACKOFF_MAX),
                },
                None => Duration::from_secs(1),
            };
            let (tx, rx) = mpsc::channel();
            let events = self.events.clone();
            thread::spawn(move || {
                for event in rx {
                    if events.send(Event::Rex(event)).is_err() {
                        break;
                    }
                }
            });
            match RexEvents::follow(session, tx) {
                Ok(child) => {
                    self.followers.insert(
                        session.clone(),
                        Follower {
                            child,
                            started: Instant::now(),
                            backoff,
                        },
                    );
                }
                Err(error) => tracing::warn!("rex events -s {session}: {error}"),
            }
        }
    }

    fn on_rex(&self, event: RexEvent, state: &State) {
        match event {
            RexEvent::BlockClosed { block, .. } => {
                self.hub.forget_block(&block);
                self.closed(state, |b| *b == block);
            }
            RexEvent::ProgramStatus { block, status, .. } => self.hub.set_status(&block, status),
            RexEvent::WindowClosed { .. } => {}
        }
    }

    /// Records the closure of every block `gone` says is gone: rexompTabs' Rex tabs and pane rows.
    fn closed(&self, state: &State, gone: impl Fn(&String) -> bool) {
        for rexomp_tab in state
            .rexomp_tabs
            .iter()
            .filter(|w| w.status != RexompTabStatus::Wrapped)
        {
            if let Some(block) = rexomp_tab.block.as_ref().filter(|b| gone(b))
                && rexomp_tab.tab.as_deref() != Some("closed")
            {
                self.server.queue(Op::RexompTabRexTabClosed {
                    slug: rexomp_tab.slug.clone(),
                    block: block.clone(),
                });
            }
        }
        for pane in state.panes.iter().filter(|p| gone(&p.block)) {
            self.server.queue(Op::PaneClosed {
                pane_id: pane.pane_id.clone(),
            });
        }
    }

    /// No live master and nobody listening.
    fn idle(&self, state: &State) -> bool {
        self.hub.subscribers() == 0
            && !state
                .masters
                .iter()
                .any(|m| m.pid.is_some_and(Process::alive))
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
