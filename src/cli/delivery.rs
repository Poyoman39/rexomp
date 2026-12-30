//! Pings of an agent that has its own message queue (Codex, agy): claimed here, sent to that queue,
//! done once the session shows them (§6.4). The queue outlives the agent, so what a session left in
//! it is withdrawn before it opens again: a ping is queued or waiting, never both. The user may open
//! another conversation in the agent's TUI: the pings follow.

use std::collections::HashMap;
use std::io;
use std::mem;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use rexomp_exec::Process;
use rexomp_store::inbox::marker;
use signal_hook::consts::{SIGHUP, SIGINT, SIGKILL, SIGQUIT, SIGTERM};
use signal_hook::iterator::Signals;

use super::current_session::CurrentSession;
use super::mailbox::{Mailbox, Pane};

const PING: &str = "REXOMP-PING ";
/// Starts the turn whose hook hands over the held pings.
const HAND_OVER: &str = "Handle the waiting rexomp messages (REXOMP-PING).";
/// How long the agent has to leave once its pane closes.
const LEAVE: Duration = Duration::from_secs(5);
/// An idle agent takes a queued ping well within this.
const UNREAD: Duration = Duration::from_secs(120);

/// Whether rexomp wrote this queued message.
pub(super) fn is_ours(text: &str) -> bool {
    text.starts_with(PING) || text == HAND_OVER
}

pub(super) enum Event {
    Wake,
    Stop,
}

pub(super) trait Queue {
    /// The agent runs, as `pid`.
    fn started(&mut self, _pid: u32) {}

    /// Whether the agent takes messages now. Until then pings stay in `new/`, for any reader.
    fn is_ready(&self) -> bool {
        true
    }

    /// What the TUI shows now, for an agent that says so before any hook runs.
    fn shown(&self) -> Option<CurrentSession> {
        None
    }

    /// The TUI shows this conversation now: every later call is about it.
    fn follow(&mut self, session: &CurrentSession);

    /// Whether the TUI left the conversation for one that cannot be told yet. A ping sent meanwhile
    /// would run where nobody reads it.
    fn is_away(&self) -> bool {
        false
    }

    fn send(&self, text: &str) -> Result<(), String>;

    /// Whether a message that starts with `start` is queued.
    fn has(&self, start: &str) -> bool;

    /// Takes back every message rexomp queued that no turn took, and returns their texts.
    fn withdraw(&self) -> Result<Vec<String>, String>;

    /// Whether queued messages wait although the agent is idle.
    fn is_stuck(&self) -> bool {
        false
    }

    /// The folders where a file [`Self::is_news`] accepts may let pings move on.
    fn folders(&self) -> Vec<PathBuf> {
        Vec::new()
    }

    fn is_news(_file: &Path) -> bool {
        false
    }
}

/// What a delivery tells and asks the runner.
struct Runner<'a> {
    switched: &'a (dyn Fn(&CurrentSession, &CurrentSession) + Sync),
    is_idle: &'a (dyn Fn() -> bool + Sync),
    log: &'a (dyn Fn(&str) + Sync),
}

struct Delivery<Q> {
    mailbox: Mailbox,
    session: CurrentSession,
    /// The transcripts of the conversations the TUI left: a turn may still show a ping there.
    left: Vec<PathBuf>,
    queue: Q,
    /// The held pings are to be handed over, and no queue has the message that does it.
    hands_over: bool,
    is_away: bool,
    unread: Unread,
}

/// Runs `command`, the agent's TUI, on this terminal until it exits, with the pane's inbox
/// delivered meanwhile. `switched` gets the old and the new conversation when the user changes it in
/// the TUI. Returns the exit code and the conversation shown last.
pub(super) fn attend<Q: Queue + Send + 'static>(
    command: &mut Command,
    pane: Option<&Pane>,
    session: CurrentSession,
    queue: Q,
    switched: impl Fn(&CurrentSession, &CurrentSession) + Sync,
    log: impl Fn(&str) + Sync,
) -> io::Result<(i32, CurrentSession)> {
    if let Some(pane) = pane
        && let Err(error) = session.record(&pane.dir, &pane.reader.block)
    {
        log(&format!("recording the session: {error}"));
    }
    let mut delivery = pane.map(|pane| Delivery::new(pane.any_mailbox(), session.clone(), queue));
    if let Some(delivery) = &delivery {
        let on_open = std::env::var("REXOMP_INBOX_ON_OPEN").unwrap_or_default();
        delivery.open(on_open != "deliver");
    }
    // Handled, not ignored: the agent would inherit an ignored signal.
    let mut signals = Signals::new([SIGINT, SIGQUIT, SIGHUP, SIGTERM])?;
    let mut child = command.spawn()?;
    let pid = child.id();
    thread::spawn(move || {
        for signal in signals.forever() {
            if signal == SIGHUP || signal == SIGTERM {
                let _ = Process::signal(pid, signal);
                thread::sleep(LEAVE);
                let _ = Process::signal(pid, SIGKILL);
            }
        }
    });
    if let Some(delivery) = &mut delivery {
        delivery.queue.started(pid);
    }
    let is_idle = || pane.is_some_and(Pane::is_idle);
    let runner = Runner {
        switched: &switched,
        is_idle: &is_idle,
        log: &log,
    };
    let (events, received) = mpsc::channel();
    let status = thread::scope(|scope| {
        if let (Some(delivery), Some(pane)) = (&mut delivery, pane) {
            let watch = delivery.watch(events.clone());
            let wake = events.clone();
            delivery
                .mailbox
                .listen(pane.hello(), move || wake.send(Event::Wake).is_ok());
            let _ = events.send(Event::Wake);
            let runner = &runner;
            scope.spawn(move || delivery.run(&received, watch, runner));
        }
        let status = child.wait();
        let _ = events.send(Event::Stop);
        status
    })?;
    let mut last = session;
    if let (Some(mut delivery), Some(pane)) = (delivery, pane) {
        delivery.follow(&runner);
        if let Err(error) = delivery.close() {
            log(&error);
        }
        CurrentSession::forget(&pane.dir, &pane.reader.block);
        last = delivery.session;
    }
    Ok((rexomp_exec::exit_code(status), last))
}

impl<Q: Queue + 'static> Delivery<Q> {
    fn new(mailbox: Mailbox, session: CurrentSession, queue: Q) -> Delivery<Q> {
        Delivery {
            mailbox,
            session,
            left: Vec::new(),
            queue,
            hands_over: false,
            is_away: false,
            unread: Unread::default(),
        }
    }

    /// Before the agent opens a session with nothing of rexomp's queued. `hold` parks what waits
    /// for the first turn instead of starting one.
    fn open(&self, hold: bool) {
        self.recover();
        if hold {
            while let Some((_, id)) = self.mailbox.claim() {
                if self.mailbox.hold(&id).is_err() {
                    self.mailbox.release(&id);
                    return;
                }
            }
        }
    }

    /// Watches the file of the shown session, the queue's folders, and the pings [`Self::open`] held
    /// for the dashboard's "deliver now": nothing is held later. A watch that fails leaves the
    /// sweep.
    fn watch(&self, events: Sender<Event>) -> Option<RecommendedWatcher> {
        let held: Vec<PathBuf> = self
            .mailbox
            .held_dirs()
            .iter()
            .filter_map(|held| held.canonicalize().ok())
            .collect();
        let asked = held.clone();
        let current = CurrentSession::file_name(&self.mailbox.block);
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let news = event.is_ok_and(|event| {
                    event.paths.iter().any(|path| {
                        Q::is_news(path)
                            || path
                                .file_name()
                                .is_some_and(|name| name == current.as_str())
                            || asked.iter().any(|held| path.starts_with(held))
                    })
                });
                if news {
                    let _ = events.send(Event::Wake);
                }
            })
            .ok()?;
        let sessions = CurrentSession::folder(&self.mailbox.dir);
        for folder in held.iter().chain([&sessions]).chain(&self.queue.folders()) {
            let _ = watcher.watch(folder, RecursiveMode::Recursive);
        }
        Some(watcher)
    }

    fn run(
        &mut self,
        events: &Receiver<Event>,
        mut watcher: Option<RecommendedWatcher>,
        runner: &Runner<'_>,
    ) {
        while let Ok(Event::Wake) = events.recv() {
            if events.try_iter().any(|event| matches!(event, Event::Stop)) {
                return;
            }
            let folders = self.queue.folders();
            if self.follow(runner)
                && let Some(watcher) = &mut watcher
            {
                Self::watch_again(watcher, &folders, &self.queue.folders());
            }
            if let Err(error) = self.deliver(runner.log) {
                (runner.log)(&error);
            }
            self.warn_unread(runner);
        }
    }

    fn watch_again(watcher: &mut RecommendedWatcher, old: &[PathBuf], new: &[PathBuf]) {
        for folder in old.iter().filter(|folder| !new.contains(folder)) {
            let _ = watcher.unwatch(folder);
        }
        for folder in new.iter().filter(|folder| !old.contains(folder)) {
            let _ = watcher.watch(folder, RecursiveMode::Recursive);
        }
    }

    /// Moves to the conversation the TUI shows, with the pings the old one did not take. Returns
    /// whether it changed.
    fn follow(&mut self, runner: &Runner<'_>) -> bool {
        let (dir, block) = (&self.mailbox.dir, &self.mailbox.block);
        if let Some(shown) = self.queue.shown() {
            let _ = shown.record(dir, block);
        }
        let Some(new) = CurrentSession::read(dir, block).filter(|new| *new != self.session) else {
            return false;
        };
        self.settle();
        // The queue belongs to the conversation, which may only have moved to another file.
        if new.id != self.session.id
            && self.has_sent()
            && let Err(error) = self.withdraw()
        {
            (runner.log)(&format!("leaving session {}: {error}", self.session.id));
            // It may be gone: a ping twice rather than never.
            self.mailbox
                .claimed()
                .iter()
                .for_each(|id| self.mailbox.release(id));
        }
        self.queue.follow(&new);
        let old = mem::replace(&mut self.session, new);
        self.left
            .retain(|left| *left != old.transcript && *left != self.session.transcript);
        if old.transcript != self.session.transcript {
            self.left.push(old.transcript.clone());
        }
        self.is_away = false;
        (runner.switched)(&old, &self.session);
        true
    }

    /// Queues every waiting ping. One the agent refuses goes back, and the next sweep tries again.
    fn deliver(&mut self, log: &dyn Fn(&str)) -> Result<(), String> {
        self.settle();
        if self.queue.is_away() {
            if !self.is_away {
                if self.has_sent() {
                    self.withdraw()?;
                }
                self.is_away = true;
                log("another conversation was opened: pings wait for its first message");
            }
            return Ok(());
        }
        self.is_away = false;
        if !self.queue.is_ready() {
            return Ok(());
        }
        // Sent again, what an interrupted turn left in the queue starts a turn.
        if self.queue.is_stuck() {
            self.withdraw()?;
        }
        self.hand_over()?;
        while let Some((text, id)) = self.mailbox.claim() {
            let Err(error) = self.queue.send(&text) else {
                continue;
            };
            if !self.queue.has(&marker(&id)) {
                self.mailbox.release(&id);
                return Err(error);
            }
        }
        Ok(())
    }

    fn has_sent(&self) -> bool {
        !self.mailbox.claimed().is_empty() || self.mailbox.holds()
    }

    /// Takes back what is queued: its pings wait again. One a turn took meanwhile stays claimed.
    fn withdraw(&mut self) -> Result<(), String> {
        let texts = self.queue.withdraw()?;
        self.mailbox
            .claimed()
            .iter()
            .filter(|id| texts.iter().any(|text| text.starts_with(&marker(id))))
            .for_each(|id| self.mailbox.release(id));
        self.hands_over |= texts.iter().any(|text| text == HAND_OVER);
        Ok(())
    }

    fn hand_over(&mut self) -> Result<(), String> {
        if !self.hands_over && !self.mailbox.is_delivery_requested() {
            return Ok(());
        }
        if self.mailbox.holds() {
            self.queue.send(HAND_OVER)?;
        }
        self.hands_over = false;
        let _ = self.mailbox.take_delivery_request();
        Ok(())
    }

    fn warn_unread(&mut self, runner: &Runner<'_>) {
        let claimed = self.mailbox.claimed();
        for id in self.unread.late(&claimed, runner.is_idle, Instant::now()) {
            (runner.log)(&format!(
                "warning: ping {id} was sent to session {} over {} s ago and no turn took it, although the agent is idle",
                self.session.id,
                UNREAD.as_secs()
            ));
        }
    }

    /// Once the agent has exited: what no turn took waits again, for this session or another
    /// master.
    fn close(&self) -> Result<(), String> {
        let withdrawn = if self.has_sent() {
            self.queue.withdraw().map(drop)
        } else {
            Ok(())
        };
        self.recover();
        withdrawn
    }

    fn settle(&self) {
        for transcript in self.left.iter().chain([&self.session.transcript]) {
            self.mailbox.settle(transcript);
        }
    }

    fn recover(&self) {
        self.settle();
        let _ = self.mailbox.recover(&self.session.transcript);
    }
}

/// The sent pings no turn took, since when the agent has been idle with them; `None` once told.
#[derive(Default)]
struct Unread(HashMap<String, Option<Instant>>);

impl Unread {
    /// The pings to warn about now, each once.
    fn late(
        &mut self,
        claimed: &[String],
        is_idle: impl FnOnce() -> bool,
        now: Instant,
    ) -> Vec<String> {
        self.0.retain(|id, _| claimed.contains(id));
        if claimed.iter().all(|id| self.0.get(id) == Some(&None)) {
            return Vec::new();
        }
        if !is_idle() {
            self.0.retain(|_, since| since.is_none());
            return Vec::new();
        }
        let mut late = Vec::new();
        for id in claimed {
            let since = self.0.entry(id.clone()).or_insert(Some(now));
            if since.is_some_and(|since| now.duration_since(since) >= UNREAD) {
                *since = None;
                late.push(id.clone());
            }
        }
        late
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    use rexomp_domain::inbox::{InboxMessage, MessageKind};
    use rexomp_store::inbox::{Inbox, InboxTarget, marker};
    use rexomp_store::paths::StateDir;

    use super::{Delivery, HAND_OVER, Queue, Runner, UNREAD, Unread};
    use crate::cli::current_session::CurrentSession;
    use crate::cli::mailbox::{Pane, Reader};

    #[derive(Default)]
    struct FakeQueue {
        items: RefCell<Vec<String>>,
        /// Fails the next sends; `true` still queues the message, as a timeout may.
        failing: Cell<Option<bool>>,
        starting: Cell<bool>,
        stuck: Cell<bool>,
        away: Cell<bool>,
        /// Ids of the conversations it moved to.
        followed: Vec<String>,
    }

    impl Queue for FakeQueue {
        fn follow(&mut self, session: &CurrentSession) {
            self.followed.push(session.id.clone());
        }

        fn is_away(&self) -> bool {
            self.away.get()
        }

        fn send(&self, text: &str) -> Result<(), String> {
            let failing = self.failing.get();
            if failing != Some(false) {
                self.items.borrow_mut().push(text.to_owned());
            }
            failing.map_or(Ok(()), |_| Err("refused".to_owned()))
        }

        fn has(&self, start: &str) -> bool {
            self.items
                .borrow()
                .iter()
                .any(|text| text.starts_with(start))
        }

        fn withdraw(&self) -> Result<Vec<String>, String> {
            Ok(self.items.take())
        }

        fn is_ready(&self) -> bool {
            !self.starting.get()
        }

        fn is_stuck(&self) -> bool {
            self.stuck.take()
        }
    }

    struct Fixture {
        _tmp: tempfile::TempDir,
        dir: StateDir,
        transcript: PathBuf,
        delivery: Delivery<FakeQueue>,
    }

    const MASTERS: InboxTarget = InboxTarget::Masters;

    impl Fixture {
        fn new(waiting: &[&str]) -> Fixture {
            let tmp = tempfile::tempdir().unwrap();
            let dir = StateDir::new(tmp.path().join("s"));
            dir.create().unwrap();
            let transcript = tmp.path().join("transcript.jsonl");
            fs::write(&transcript, "").unwrap();
            let pane = Pane {
                dir: dir.clone(),
                reader: Reader {
                    role: "master".to_owned(),
                    block: "b".to_owned(),
                    is_caller: true,
                    ..Reader::default()
                },
            };
            let fixture = Fixture {
                delivery: Delivery::new(
                    pane.mailbox().unwrap(),
                    CurrentSession {
                        id: "first".to_owned(),
                        transcript: transcript.clone(),
                    },
                    FakeQueue::default(),
                ),
                _tmp: tmp,
                dir,
                transcript,
            };
            waiting.iter().for_each(|id| fixture.post(id));
            fixture
        }

        fn post(&self, id: &str) {
            let message = InboxMessage {
                id: id.to_owned(),
                kind: MessageKind::Wrap,
                from: "w".to_owned(),
                text: "w wrapped".to_owned(),
                reference: None,
            };
            assert!(Inbox::post(&self.dir, &message).unwrap());
        }

        fn deliver(&mut self) -> Result<(), String> {
            self.delivery.deliver(&|_| ())
        }

        /// The TUI shows `id`, in a transcript of its own.
        fn show(&mut self, id: &str, transcript: &str) -> PathBuf {
            let transcript = self.transcript.with_file_name(transcript);
            fs::write(&transcript, "").unwrap();
            let current = CurrentSession {
                id: id.to_owned(),
                transcript: transcript.clone(),
            };
            current.record(&self.dir, "b").unwrap();
            self.delivery.follow(&Runner {
                switched: &|_, _| (),
                is_idle: &|| true,
                log: &|_| (),
            });
            transcript
        }

        fn queued(&self) -> Vec<String> {
            self.delivery.queue.items.borrow().clone()
        }

        /// Ids waiting, claimed, held, and how many are done.
        fn states(&self) -> (Vec<String>, Vec<String>, Vec<String>, usize) {
            let held = Inbox::held_in(&self.dir, &MASTERS, "b").unwrap();
            (
                Inbox::pending(&self.dir).unwrap(),
                Inbox::claimed_by(&self.dir, "b").unwrap(),
                held.into_iter().map(|message| message.id).collect(),
                Inbox::done_count(&self.dir).unwrap(),
            )
        }
    }

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn a_ping_is_queued_once_and_stays_claimed_until_its_turn() {
        let mut fixture = Fixture::new(&["1", "2"]);
        fixture.delivery.open(false);
        fixture.deliver().unwrap();
        fixture.deliver().unwrap();
        let queued = fixture.queued();
        assert_eq!(queued.len(), 2);
        assert!(queued[0].starts_with(&marker("1")) && queued[1].starts_with(&marker("2")));
        assert_eq!(fixture.states(), (ids(&[]), ids(&["1", "2"]), ids(&[]), 0));

        // The hook of ping 1 failed, but its turn is in the transcript.
        fs::write(&fixture.transcript, &queued[0]).unwrap();
        fixture.deliver().unwrap();
        assert_eq!(fixture.states(), (ids(&[]), ids(&["2"]), ids(&[]), 1));
    }

    #[test]
    fn a_refused_ping_waits_for_the_next_sweep_and_one_queued_despite_an_error_does_not() {
        let mut fixture = Fixture::new(&["1"]);
        fixture.delivery.queue.failing.set(Some(false));
        assert!(fixture.deliver().is_err());
        assert_eq!(fixture.states(), (ids(&["1"]), ids(&[]), ids(&[]), 0));

        fixture.delivery.queue.failing.set(Some(true));
        assert_eq!(fixture.deliver(), Ok(()));
        assert_eq!(fixture.states(), (ids(&[]), ids(&["1"]), ids(&[]), 0));
        assert_eq!(fixture.queued().len(), 1);
    }

    #[test]
    fn what_waits_at_open_is_held_until_the_dashboard_asks_for_it() {
        let mut fixture = Fixture::new(&["1"]);
        fixture.delivery.open(true);
        fixture.post("2");
        fixture.deliver().unwrap();
        assert_eq!(
            fixture.queued().len(),
            1,
            "only the live ping starts a turn"
        );
        assert_eq!(fixture.states(), (ids(&[]), ids(&["2"]), ids(&["1"]), 0));

        let (events, received) = mpsc::channel();
        let watcher = fixture.delivery.watch(events);
        assert!(watcher.is_some());
        assert_eq!(Inbox::request_delivery(&fixture.dir).unwrap(), 1);
        assert!(received.recv_timeout(Duration::from_secs(10)).is_ok());
        fixture.delivery.queue.failing.set(Some(false));
        assert!(fixture.deliver().is_err());
        fixture.delivery.queue.failing.set(None);
        fixture.deliver().unwrap();
        fixture.deliver().unwrap();
        assert_eq!(fixture.queued()[1..], [HAND_OVER]);
    }

    #[test]
    fn a_restart_neither_loses_nor_repeats_a_queued_ping() {
        let mut fixture = Fixture::new(&["ran", "waits"]);
        fixture.deliver().unwrap();
        fs::write(&fixture.transcript, marker("ran")).unwrap();
        fixture.delivery.close().unwrap();
        assert!(fixture.queued().is_empty());
        assert_eq!(fixture.states(), (ids(&["waits"]), ids(&[]), ids(&[]), 1));

        // Killed instead of closed: the claim is still there when the session opens again.
        fixture.deliver().unwrap();
        fixture.delivery.queue.withdraw().unwrap();
        fixture.delivery.open(true);
        assert_eq!(fixture.states(), (ids(&[]), ids(&[]), ids(&["waits"]), 1));
        fixture.delivery.close().unwrap();
        assert_eq!(fixture.states(), (ids(&["waits"]), ids(&[]), ids(&[]), 1));
    }

    #[test]
    fn a_ping_stays_with_every_reader_until_the_agent_can_take_it() {
        let mut fixture = Fixture::new(&["1"]);
        fixture.delivery.queue.starting.set(true);
        fixture.deliver().unwrap();
        assert_eq!(fixture.states(), (ids(&["1"]), ids(&[]), ids(&[]), 0));
        fixture.delivery.queue.starting.set(false);
        fixture.deliver().unwrap();
        assert_eq!(fixture.states(), (ids(&[]), ids(&["1"]), ids(&[]), 0));
    }

    #[test]
    fn what_an_interrupted_turn_left_queued_is_sent_again_once() {
        let mut fixture = Fixture::new(&["1-ran", "2-left"]);
        fixture.deliver().unwrap();
        // The agent took "ran" out of its queue, and its transcript shows it only later.
        fixture.delivery.queue.items.borrow_mut().remove(0);
        fixture.delivery.queue.stuck.set(true);
        fixture.deliver().unwrap();
        assert_eq!(fixture.queued().len(), 1);
        assert!(fixture.queued()[0].starts_with(&marker("2-left")));
        assert_eq!(
            fixture.states(),
            (ids(&[]), ids(&["1-ran", "2-left"]), ids(&[]), 0)
        );
    }

    #[test]
    fn a_ping_queued_in_the_conversation_the_user_left_arrives_once_in_the_new_one() {
        let mut fixture = Fixture::new(&["1-took", "2-left"]);
        fixture.deliver().unwrap();
        // Its turn runs in the old conversation, whose transcript shows it only later.
        fixture.delivery.queue.items.borrow_mut().remove(0);
        fixture.show("second", "second.jsonl");
        assert!(fixture.queued().is_empty());
        assert_eq!(
            fixture.states(),
            (ids(&["2-left"]), ids(&["1-took"]), ids(&[]), 0)
        );
        assert_eq!(fixture.delivery.queue.followed, ["second"]);

        fs::write(&fixture.transcript, marker("1-took")).unwrap();
        fixture.deliver().unwrap();
        fixture.deliver().unwrap();
        assert_eq!(fixture.queued().len(), 1);
        assert_eq!(fixture.states(), (ids(&[]), ids(&["2-left"]), ids(&[]), 1));
    }

    #[test]
    fn a_conversation_that_moves_to_another_file_keeps_its_queue() {
        let mut fixture = Fixture::new(&["1"]);
        fixture.deliver().unwrap();
        let moved = fixture.show("first", "moved.jsonl");
        assert_eq!(fixture.queued().len(), 1);
        assert_eq!(fixture.states(), (ids(&[]), ids(&["1"]), ids(&[]), 0));
        fs::write(moved, marker("1")).unwrap();
        fixture.deliver().unwrap();
        assert_eq!(fixture.states(), (ids(&[]), ids(&[]), ids(&[]), 1));
    }

    #[test]
    fn no_ping_stays_queued_where_the_user_is_not() {
        let mut fixture = Fixture::new(&["1", "2"]);
        fixture.delivery.open(true);
        assert_eq!(Inbox::request_delivery(&fixture.dir).unwrap(), 1);
        fixture.post("3");
        fixture.deliver().unwrap();
        assert_eq!(fixture.queued().len(), 2);

        fixture.delivery.queue.away.set(true);
        fixture.post("4");
        fixture.deliver().unwrap();
        assert!(fixture.queued().is_empty());
        assert_eq!(
            fixture.states(),
            (ids(&["3", "4"]), ids(&[]), ids(&["1", "2"]), 0)
        );
        fixture.delivery.queue.away.set(false);
        fixture.deliver().unwrap();
        let queued = fixture.queued();
        assert_eq!(queued.len(), 3);
        assert_eq!(queued[0], HAND_OVER);
    }

    #[test]
    fn a_ping_an_idle_agent_does_not_take_is_told_once() {
        let mut unread = Unread::default();
        let start = Instant::now();
        let mut late = |claimed: &[&str], idle: bool, after: Duration| {
            unread.late(&ids(claimed), || idle, start + after)
        };
        let second = Duration::from_secs(1);
        assert!(late(&["1"], true, Duration::ZERO).is_empty());
        assert!(late(&["1"], false, UNREAD).is_empty());
        assert!(late(&["1"], true, UNREAD).is_empty(), "idle only since");
        assert!(late(&["1", "2"], true, UNREAD + second).is_empty());
        assert_eq!(late(&["1", "2"], true, UNREAD * 2), ["1"]);
        assert_eq!(late(&["1", "2"], true, UNREAD * 2 + second), ["2"]);
        assert!(late(&["1", "2"], true, UNREAD * 4).is_empty());
    }
}
