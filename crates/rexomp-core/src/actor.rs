//! The core (§4.1, §5, §10.8): leader lock, intent apply loop, socket, notifications, the inbox
//! notifier and recovery, and Rex's events. One event loop; slow work runs on its own threads.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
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
use serde_json::{Value, json};

use crate::plugins::{Hosting, MakePlugins};
use crate::scheduler::{Scheduler, TriggerSetup};
use crate::server::{Hub, Server, SocketFile};
use crate::subs::{Now, Subs};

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
pub(crate) struct Leader {
    file: File,
}

impl Leader {
    pub(crate) fn try_acquire(dir: &StateDir) -> Result<Option<Leader>, CoreError> {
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

pub(crate) enum Event {
    /// Something in `intents/` changed.
    Changed,
    /// `intents.kick` or an intent the core queued itself.
    Kick,
    InboxChanged,
    TriggersChanged,
    Rex(RexEvent),
    /// The sweep's look at Rex.
    Swept(Swept),
    /// Rex's look at a finished sub's block.
    Looked(Looked),
    Stop,
}

#[derive(Default)]
pub(crate) struct Swept {
    /// Blocks of rexompTabs and panes that were known before Rex listed its own, and not in that list.
    closed: BTreeSet<String>,
    /// Blocks of subs and of their callers that Rex does not have any more.
    gone: Vec<String>,
    /// Those of them that a window has, `None` as when `closed` is unknown.
    in_window: Option<BTreeSet<String>>,
    /// All the records of a sub's block, for what its follower may have missed.
    records: Vec<(String, Vec<Value>)>,
}

pub(crate) struct Looked {
    block: String,
    /// Whether a window has it, and its records; `None` when Rex did not say.
    seen: Option<(bool, Vec<Value>)>,
}

/// What the sweep asks Rex about subs.
#[derive(Default)]
struct SubSweep {
    /// Their blocks and their callers'.
    blocks: BTreeSet<String>,
    /// The ones to read the records of.
    unread: Vec<String>,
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
    /// The records of its subs were read since it streams.
    read: bool,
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
        let rex = Arc::new(RexCli::new(RexCli::DEADLINE));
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
            subs: Subs::default(),
            watcher,
            watching_subs: false,
        };
        let exit = looped.serve(&inbox);
        signal_handle.close();
        for follower in looped.followers.values_mut() {
            let _ = follower.child.kill();
            let _ = follower.child.wait();
        }
        drop(looped);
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
        // Watched from the first sub on (`Loop::watch_subs`).
        let beside_tabs =
            |root: PathBuf| tabs_path.with_file_name(root.file_name().unwrap_or_default());
        let subs_path = beside_tabs(Inbox::subs_root(dir));
        let agents_path = beside_tabs(Inbox::agents_root(dir));
        let triggers_path =
            triggers.map(|path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned()));
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let into = |root: &Path| {
                event
                    .as_ref()
                    .is_ok_and(|event| event.paths.iter().any(|path| path.starts_with(root)))
            };
            let inboxes = [&inbox_path, &tabs_path, &subs_path, &agents_path];
            let _ = sender.send(if inboxes.into_iter().any(|root| into(root)) {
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

    /// Claimed and held messages in the rexompTabs' and subs' inboxes whose block Rex no longer has
    /// (`live`), searched in the transcript of that tab (slug → transcript) or sub.
    fn recover_tabs(
        dir: &StateDir,
        live: &BTreeMap<String, String>,
        transcripts: &BTreeMap<String, Option<String>>,
        subs: &[(InboxTarget, Option<String>)],
        events: &Sender<Event>,
    ) {
        let tabs = Inbox::tabs(dir)
            .unwrap_or_default()
            .into_iter()
            .map(|slug| {
                let transcript = transcripts.get(&slug).cloned().flatten();
                (InboxTarget::Tab(slug), transcript)
            });
        for (target, transcript) in tabs.chain(subs.iter().cloned()) {
            for owner in Inbox::owners_in(dir, &target).unwrap_or_default() {
                if live.contains_key(&owner) {
                    continue;
                }
                let transcript = transcript.as_deref().map(Path::new);
                match Inbox::recover_in(dir, &target, &owner, transcript) {
                    Ok(recovered) if recovered.done + recovered.requeued > 0 => {
                        tracing::info!(?target, block = %owner, done = recovered.done, requeued = recovered.requeued, "recovered an agent's claims");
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

    /// Each block with its window, empty for a detached one. `None` when that is unknown: no
    /// session to list, or one that could not be.
    fn live_blocks(rex: &dyn Rex, sessions: &BTreeSet<String>) -> Option<BTreeMap<String, String>> {
        if sessions.is_empty() {
            return None;
        }
        sessions
            .iter()
            .try_fold(BTreeMap::new(), |mut live, session| {
                let blocks = rex.block_ls(session).ok()?;
                live.extend(blocks.into_iter().map(|b| (b.block_id, b.window_id)));
                Some(live)
            })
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
    rex: Arc<RexCli>,
    events: &'a Sender<Event>,
    followers: BTreeMap<String, Follower>,
    scheduler: Option<Scheduler>,
    /// The sweep's thread, while it recovers claims and lists Rex blocks.
    sweeping: Option<JoinHandle<()>>,
    stagger: Option<Stagger>,
    subs: Subs,
    watcher: Option<notify::RecommendedWatcher>,
    watching_subs: bool,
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
            let mut current = false;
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
                        .any(|doc| matches!(doc, Doc::RexompTabs | Doc::Masters | Doc::Subs));
                    current = drained.blocked.is_none();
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
            // Its ops are applied before the next step: without that, it would repeat them.
            if current {
                inbox_dirty |= self.step_subs(state);
            }
            if sessions_dirty {
                sessions_dirty = false;
                self.follow(state);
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
            let step_due = self
                .subs
                .due()
                .filter(|_| current && !state.subs.is_empty());
            let wait = [self.stagger.as_ref().map(|s| s.at), step_due]
                .into_iter()
                .flatten()
                .fold(wait, |wait, at| {
                    wait.min(at.saturating_duration_since(Instant::now()))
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
                    Event::Swept(swept) => self.on_swept(swept, state),
                    Event::Looked(looked) => self.on_looked(looked),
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
    /// each agent with messages waiting in its own inbox.
    fn notify_inbox(&mut self, state: &State) {
        self.notify_own(state);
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
            json!(InboxAvailable {
                count,
                ..InboxAvailable::default()
            }),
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

    /// A rexompTab's inbox, a sub's and its caller's have one reader each: no preference, no
    /// stagger.
    fn notify_own(&self, state: &State) {
        let tabs = Inbox::tabs(self.dir).unwrap_or_default();
        let subs = Subs::open(state).map(|sub| InboxTarget::Sub(sub.id.clone()));
        let callers: BTreeSet<&str> = state
            .subs
            .values()
            .map(|sub| &sub.caller)
            .filter(|caller| matches!(Subs::inbox(caller), InboxTarget::Agent(_)))
            .map(|caller| caller.block.as_str())
            .collect();
        let callers = callers
            .into_iter()
            .map(|block| InboxTarget::Agent(block.to_owned()));
        for target in tabs
            .into_iter()
            .map(InboxTarget::Tab)
            .chain(subs)
            .chain(callers)
        {
            let count = Inbox::pending_in(self.dir, &target).map_or(0, |ids| ids.len());
            if count > 0 {
                self.hub.announce(&target, count);
            }
        }
    }

    /// Takes the next step of the subs' lives; whether it changed anything. Costs nothing to who
    /// has no sub.
    fn step_subs(&mut self, state: &State) -> bool {
        if state.subs.is_empty() {
            return false;
        }
        self.watch_subs();
        let now = Now {
            at: Instant::now(),
            millis: self.clock.millis(),
        };
        let step = self.subs.step(self.dir, state, self.hub, &now);
        if !step.close.is_empty() {
            let rex = Arc::clone(&self.rex);
            thread::spawn(move || {
                for block in step.close {
                    if let Err(error) = rex.block_close(&block) {
                        tracing::warn!("closing the subagent in {block}: {error}");
                    }
                }
            });
        }
        if !step.look.is_empty() {
            let (rex, events) = (Arc::clone(&self.rex), self.events.clone());
            thread::spawn(move || {
                for block in step.look {
                    let seen = rex.block_inspect(&block).ok().and_then(|place| {
                        let in_window = !place.block.window_id.is_empty();
                        Some((in_window, rex.program_status(&block).ok()?))
                    });
                    let _ = events.send(Event::Looked(Looked { block, seen }));
                }
            });
        }
        let changed = !step.ops.is_empty();
        for op in step.ops {
            self.server.queue(op);
        }
        changed
    }

    fn watch_subs(&mut self) {
        if std::mem::replace(&mut self.watching_subs, true) {
            return;
        }
        let Some(watcher) = &mut self.watcher else {
            return;
        };
        for root in [Inbox::subs_root(self.dir), Inbox::agents_root(self.dir)] {
            let _ = fs::create_dir_all(&root);
            if let Err(error) = watcher.watch(&root, RecursiveMode::Recursive) {
                tracing::warn!("no watch of {}: {error}", root.display());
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
        let params = json!(InboxAvailable {
            count,
            ..InboxAvailable::default()
        });
        for master in &stagger.masters {
            self.hub
                .send_to_master(master, notification::INBOX_AVAILABLE, params.clone());
        }
    }

    /// Rex followers here; claims of dead masters (§6.4 step 5) and panes Rex no longer has on a
    /// thread, which reports what is closed as [`Event::Swept`].
    fn sweep(&mut self, state: &State) {
        let sessions = Self::sessions(state);
        self.follow(state);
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
            .map(|master| (master.id.clone(), master.session_file.clone()))
            .collect();
        let transcripts: BTreeMap<String, Option<String>> = state
            .rexomp_tabs
            .iter()
            .map(|tab| (tab.slug.clone(), tab.session_file.clone()))
            .collect();
        let subs: Vec<(InboxTarget, Option<String>)> = Subs::open(state)
            .map(|sub| (InboxTarget::Sub(sub.id.clone()), sub.transcript.clone()))
            .collect();
        let asked = self.sub_sweep(state);
        let mut known = Self::known_blocks(state);
        let (dir, rex, events) = (self.dir.clone(), Arc::clone(&self.rex), self.events.clone());
        self.sweeping = Some(thread::spawn(move || {
            Core::recover(&dir, &dead, &events);
            if sessions.is_empty() && asked.blocks.is_empty() {
                Core::recover_tabs(&dir, &BTreeMap::new(), &transcripts, &subs, &events);
                return;
            }
            let live = Core::live_blocks(rex.as_ref(), &sessions);
            let in_window = live.as_ref().map(|live| {
                live.iter()
                    .filter(|(block, window)| asked.blocks.contains(*block) && !window.is_empty())
                    .map(|(block, _)| block.clone())
                    .collect()
            });
            let gone: Vec<String> = asked
                .blocks
                .into_iter()
                .filter(|block| !live.as_ref().is_some_and(|live| live.contains_key(block)))
                .filter(|block| rex.block_gone(block))
                .collect();
            let records = asked
                .unread
                .into_iter()
                .filter_map(|block| Some((rex.program_status(&block).ok()?, block)))
                .map(|(records, block)| (block, records))
                .collect();
            if let Some(live) = &live {
                Core::recover_tabs(&dir, live, &transcripts, &subs, &events);
            }
            match &live {
                Some(live) => known.retain(|block| !live.contains_key(block)),
                None => known.clear(),
            }
            let _ = events.send(Event::Swept(Swept {
                closed: known,
                gone,
                in_window,
                records,
            }));
        }));
    }

    /// A follower only streams what changes: the records of its subs' blocks are read when it
    /// starts, and once more at the next sweep for what changed while it was connecting.
    fn sub_sweep(&mut self, state: &State) -> SubSweep {
        let mut asked = SubSweep::default();
        for sub in state.subs.values() {
            let open = sub.status.is_running() || sub.block.is_some();
            let inbox = Subs::inbox(&sub.caller);
            let has_inbox = || {
                matches!(inbox, InboxTarget::Agent(_))
                    && inbox.root(self.dir).is_ok_and(|root| root.exists())
            };
            if open || has_inbox() {
                asked.blocks.insert(sub.caller.block.clone());
            }
            asked.blocks.extend(sub.block.clone());
            if let Some(block) = sub.block.as_ref().filter(|_| sub.status.is_running())
                && self
                    .followers
                    .get(&sub.rex_session)
                    .is_none_or(|follower| !follower.read)
            {
                asked.unread.push(block.clone());
            }
        }
        for follower in self.followers.values_mut() {
            follower.read |= follower.started.elapsed() >= SWEEP / 2;
        }
        asked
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
        for sub in state
            .subs
            .values()
            .filter(|sub| sub.block.is_none() && sub.ended_at.is_some_and(|at| at < wrapped_before))
        {
            self.server.queue(Op::SubRemoved { id: sub.id.clone() });
            let inbox = InboxTarget::Sub(sub.id.clone());
            let files = fs::remove_dir_all(self.dir.sub(&sub.id));
            if let Err(error) = Inbox::remove(self.dir, &inbox) {
                tracing::warn!("pruning the inbox of subagent {}: {error}", sub.id);
            }
            if let Err(error) = files
                && error.kind() != io::ErrorKind::NotFound
            {
                tracing::warn!("pruning the files of subagent {}: {error}", sub.id);
            }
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

    /// Rex sessions the project uses: active rexompTabs', live masters' and open subs'.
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
            .chain(Subs::open(state).map(|sub| sub.rex_session.clone()))
            .filter(|s| !s.is_empty())
            .collect()
    }

    /// Keeps one `rex events` per session, restarting a stream that ended with a backoff.
    fn follow(&mut self, state: &State) {
        let sessions = Self::sessions(state);
        self.followers.retain(|session, follower| {
            let keep = sessions.contains(session);
            if !keep {
                let _ = follower.child.kill();
                let _ = follower.child.wait();
            }
            keep
        });
        for session in &sessions {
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
                            read: false,
                        },
                    );
                }
                Err(error) => tracing::warn!("rex events -s {session}: {error}"),
            }
        }
    }

    fn on_rex(&mut self, event: RexEvent, state: &State) {
        match event {
            RexEvent::BlockClosed { block, .. } => {
                self.hub.forget_block(&block);
                self.closed(state, |b| *b == block);
                if !state.subs.is_empty() {
                    self.subs.closed([block]);
                }
            }
            RexEvent::ProgramStatus {
                block, id, status, ..
            } => self.hub.set_status(&block, id, status),
            RexEvent::ProgramStatusRemoved { block, ids, .. } => {
                self.hub.remove_status(&block, &ids);
            }
            RexEvent::WindowClosed { .. } => {}
        }
    }

    fn on_swept(&mut self, swept: Swept, state: &State) {
        self.closed(state, |block| swept.closed.contains(block));
        self.subs.closed(swept.gone);
        if let Some(in_window) = swept.in_window {
            self.subs.swept(state, &in_window, self.clock.millis());
        }
        for (block, records) in swept.records {
            self.hub.set_records(&block, records);
        }
    }

    fn on_looked(&mut self, Looked { block, seen }: Looked) {
        let in_window = seen.map(|(in_window, records)| {
            self.hub.set_records(&block, records);
            in_window
        });
        self.subs.looked(block, in_window, self.clock.millis());
    }

    /// What a sweep may find closed: a block opened after it asked Rex is not in Rex's answer.
    fn known_blocks(state: &State) -> BTreeSet<String> {
        let tabs = state.rexomp_tabs.iter().filter_map(|tab| tab.block.clone());
        let panes = state.panes.iter().map(|pane| pane.block.clone());
        tabs.chain(panes).collect()
    }

    /// Records the closure of every block `gone` says is gone: rexompTabs' Rex tabs and pane rows.
    fn closed(&self, state: &State, gone: impl Fn(&String) -> bool) {
        for rexomp_tab in state
            .rexomp_tabs
            .iter()
            .filter(|w| w.status != RexompTabStatus::Wrapped)
        {
            if let Some(block) = rexomp_tab.block.as_ref().filter(|b| gone(b))
                && !rexomp_tab.tab_closed()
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

    /// No live master, nobody listening and no sub to follow.
    fn idle(&self, state: &State) -> bool {
        self.hub.subscribers() == 0
            && !state.subs.values().any(|sub| sub.status.is_running())
            && !state
                .masters
                .iter()
                .any(|m| m.pid.is_some_and(Process::alive))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    use rexomp_domain::ops::Op;
    use rexomp_domain::state::{Pane, PaneKind, PaneState, State, Sub, SubCaller, SubStatus};
    use rexomp_exec::{Cmd, ExecError, Output, Runner};
    use rexomp_rex::RexCli;
    use rexomp_store::clock::SystemClock;
    use rexomp_store::inbox::Inbox;
    use rexomp_store::intents::{IntentFile, Intents};
    use rexomp_store::paths::StateDir;
    use rexomp_store::status::CoreStatus;

    use super::{Core, Event, Leader, Loop, Swept};
    use crate::plugins::Hosting;
    use crate::server::{Hub, Server};
    use crate::subs::Subs;

    struct NoRex;

    impl Runner for NoRex {
        fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
            panic!("{cmd}");
        }
    }

    struct Fixture {
        _tmp: tempfile::TempDir,
        dir: StateDir,
        hub: Arc<Hub>,
        server: Arc<Server>,
        events: mpsc::Sender<Event>,
        _received: mpsc::Receiver<Event>,
    }

    impl Fixture {
        fn new() -> Fixture {
            let tmp = tempfile::tempdir().unwrap();
            let dir = StateDir::new(tmp.path().join("s"));
            dir.create().unwrap();
            let (events, received) = mpsc::channel();
            let hub = Arc::new(Hub::default());
            let server = Arc::new(Server {
                dir: dir.clone(),
                hub: Arc::clone(&hub),
                events: events.clone(),
                locate: Box::new(|_| None),
                plugins: Hosting::new(Arc::clone(&hub), dir.clone(), None),
            });
            Fixture {
                _tmp: tmp,
                dir,
                hub,
                server,
                events,
                _received: received,
            }
        }

        fn looped(&self) -> Loop<'_> {
            let rex = RexCli::with_runner(Arc::new(NoRex), Duration::ZERO, Duration::ZERO);
            Loop {
                dir: &self.dir,
                clock: &SystemClock,
                hub: &self.hub,
                server: &self.server,
                rex: Arc::new(rex),
                events: &self.events,
                followers: BTreeMap::new(),
                scheduler: None,
                sweeping: None,
                stagger: None,
                subs: Subs::default(),
                watcher: Core::watch(&self.dir, &self.events, None),
                watching_subs: false,
            }
        }
    }

    fn pane(id: &str) -> Pane {
        Pane {
            pane_id: id.to_owned(),
            block: format!("block:{id}"),
            anchor: "block:master".to_owned(),
            col: None,
            kind: PaneKind::Service,
            label: id.to_owned(),
            key: None,
            rows: None,
            state: PaneState::Running,
            done_at: None,
            host_pid: None,
            runner_pid: None,
            child_pgid: None,
            owner_pid: None,
            created_at: 1,
        }
    }

    fn sub() -> Sub {
        Sub {
            id: "a".to_owned(),
            name: "coder".to_owned(),
            title: None,
            caller: SubCaller {
                block: "block:master".to_owned(),
                role: "master".to_owned(),
                slug: None,
            },
            agent: "omp".to_owned(),
            model: None,
            effort: None,
            write: true,
            cwd: "/r".to_owned(),
            rex_session: "session:s".to_owned(),
            block: Some("block:a".to_owned()),
            status: SubStatus::Starting,
            session: None,
            transcript: None,
            started_at: 1,
            resumed_at: None,
            ended_at: None,
            answer: None,
        }
    }

    #[test]
    fn a_sweep_without_a_master_or_tab_lists_the_sub_s_session_and_never_takes_no_list_for_empty() {
        let mut state = State::default();
        let rex = RexCli::with_runner(Arc::new(NoRex), Duration::ZERO, Duration::ZERO);
        assert_eq!(Core::live_blocks(&rex, &Loop::sessions(&state)), None);
        state.subs.insert("a".to_owned(), sub());
        assert!(Loop::sessions(&state).contains("session:s"));
    }

    #[test]
    fn a_pane_opened_while_the_sweep_asks_rex_keeps_its_row() {
        let core = Fixture::new();
        let mut looped = core.looped();
        let mut state = State::default();
        state.panes.push(pane("closed"));
        // Rex's list is empty; the second pane opens before the answer is handled.
        let swept = Swept {
            closed: Loop::known_blocks(&state),
            ..Swept::default()
        };
        state.panes.push(pane("new"));
        looped.on_swept(swept, &state);
        let queued: Vec<Op> = Intents::list(&core.dir)
            .unwrap()
            .iter()
            .filter_map(|file| match Intents::read(file).unwrap()? {
                IntentFile::Intent(intent) => Some(intent.op),
                _ => None,
            })
            .collect();
        let pane_id = "closed".to_owned();
        assert_eq!(queued, [Op::PaneClosed { pane_id }]);
    }

    #[test]
    fn without_a_sub_the_core_adds_no_folder_no_watch_no_intent_and_no_rex_call() {
        let core = Fixture::new();
        let dir = core.dir.clone();
        let mut looped = core.looped();
        let roots = [Inbox::subs_root(&dir), Inbox::agents_root(&dir)];
        let mut state = State::default();
        assert!(!looped.step_subs(&state));
        assert!(looped.sub_sweep(&state).blocks.is_empty());
        looped.follow(&state);
        looped.housekeep(&state);
        assert!(looped.followers.is_empty() && !looped.watching_subs);
        assert!(roots.iter().all(|root| !root.exists()));
        assert!(Intents::list(&dir).unwrap().is_empty());

        let sub = sub();
        state.subs.insert(sub.id.clone(), sub);
        looped.step_subs(&state);
        assert!(looped.watching_subs && roots.iter().all(|root| root.is_dir()));
        let asked = looped.sub_sweep(&state);
        assert_eq!(asked.unread, ["block:a"]);
        assert_eq!(asked.blocks.len(), 2);
    }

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
