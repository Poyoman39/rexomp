//! Pings of an agent that has its own message queue (Codex, agy): claimed here, sent to that queue,
//! done once the session shows them (§6.4). The queue outlives the agent, so what a session left in
//! it is withdrawn before it opens again: a ping is queued or waiting, never both.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use rexomp_exec::Process;
use rexomp_store::inbox::{Inbox, marker};
use signal_hook::consts::{SIGHUP, SIGINT, SIGKILL, SIGQUIT, SIGTERM};
use signal_hook::iterator::Signals;

use super::mailbox::{Mailbox, Pane};

const PING: &str = "REXOMP-PING ";
/// Starts the turn whose hook hands over the held pings.
const HAND_OVER: &str = "Handle the waiting rexomp messages (REXOMP-PING).";
/// How long the agent has to leave once its pane closes.
const LEAVE: Duration = Duration::from_secs(5);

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

pub(super) struct Delivery<Q> {
    pub(super) mailbox: Mailbox,
    pub(super) transcript: PathBuf,
    pub(super) queue: Q,
}

/// Runs `command`, the agent's TUI, on this terminal until it exits, with the pane's inbox
/// delivered meanwhile.
pub(super) fn attend<Q: Queue + Sync + 'static>(
    command: &mut Command,
    pane: Option<&Pane>,
    transcript: PathBuf,
    queue: Q,
    log: impl Fn(&str) + Sync,
) -> io::Result<i32> {
    let mut delivery = pane.and_then(Pane::mailbox).map(|mailbox| Delivery {
        mailbox,
        transcript,
        queue,
    });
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
    let (events, received) = mpsc::channel();
    let _watch = delivery
        .as_ref()
        .and_then(|delivery| delivery.watch(events.clone()));
    let status = thread::scope(|scope| {
        if let (Some(delivery), Some(pane)) = (&delivery, pane) {
            let wake = events.clone();
            delivery
                .mailbox
                .listen(pane.hello(), move || wake.send(Event::Wake).is_ok());
            let _ = events.send(Event::Wake);
            let log = &log;
            scope.spawn(move || delivery.run(&received, log));
        }
        let status = child.wait();
        let _ = events.send(Event::Stop);
        status
    })?;
    if let Some(Err(error)) = delivery.as_ref().map(Delivery::close) {
        log(&error);
    }
    Ok(rexomp_exec::exit_code(status))
}

impl<Q: Queue + 'static> Delivery<Q> {
    /// Before the agent opens a session with nothing of rexomp's queued. `hold` parks what waits
    /// for the first turn instead of starting one.
    fn open(&self, hold: bool) {
        self.recover();
        if hold {
            while let Some((_, id)) = self.mailbox.claim() {
                let Mailbox {
                    dir, target, block, ..
                } = &self.mailbox;
                if Inbox::hold_in(dir, target, block, &id).is_err() {
                    self.mailbox.release(&id);
                    return;
                }
            }
        }
    }

    /// Watches the queue's folders, and the pings [`Self::open`] held for the dashboard's "deliver
    /// now": nothing is held later. A watch that fails leaves the sweep.
    fn watch(&self, events: Sender<Event>) -> Option<RecommendedWatcher> {
        let Mailbox {
            dir, target, block, ..
        } = &self.mailbox;
        let held = Inbox::held_dir(dir, target, block)
            .ok()
            .filter(|_| self.holds())
            .and_then(|held| held.canonicalize().ok());
        let folders = self.queue.folders();
        if held.is_none() && folders.is_empty() {
            return None;
        }
        let asked = held.clone();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                let news = event.is_ok_and(|event| {
                    event.paths.iter().any(|path| {
                        Q::is_news(path)
                            || asked.as_ref().is_some_and(|held| path.starts_with(held))
                    })
                });
                if news {
                    let _ = events.send(Event::Wake);
                }
            })
            .ok()?;
        for folder in held.iter().chain(&folders) {
            let _ = watcher.watch(folder, RecursiveMode::Recursive);
        }
        Some(watcher)
    }

    fn run(&self, events: &Receiver<Event>, log: impl Fn(&str)) {
        while let Ok(Event::Wake) = events.recv() {
            if events.try_iter().any(|event| matches!(event, Event::Stop)) {
                return;
            }
            if let Err(error) = self.deliver() {
                log(&error);
            }
        }
    }

    /// Queues every waiting ping. One the agent refuses goes back, and the next sweep tries again.
    fn deliver(&self) -> Result<(), String> {
        let Mailbox {
            dir, target, block, ..
        } = &self.mailbox;
        let _ = Inbox::settle_in(dir, target, block, &self.transcript);
        if !self.queue.is_ready() {
            return Ok(());
        }
        if self.queue.is_stuck() {
            self.requeue()?;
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

    /// Sends again what an interrupted turn left in the queue, which starts a turn.
    fn requeue(&self) -> Result<(), String> {
        let Mailbox {
            dir, target, block, ..
        } = &self.mailbox;
        let texts = self.queue.withdraw()?;
        let claimed = Inbox::claimed_by_in(dir, target, block).unwrap_or_default();
        claimed
            .iter()
            .filter(|id| texts.iter().any(|text| text.starts_with(&marker(id))))
            .for_each(|id| self.mailbox.release(id));
        if texts.iter().any(|text| text == HAND_OVER) && self.holds() {
            self.queue.send(HAND_OVER)?;
        }
        Ok(())
    }

    fn hand_over(&self) -> Result<(), String> {
        let Mailbox {
            dir, target, block, ..
        } = &self.mailbox;
        if !Inbox::is_delivery_requested(dir, target, block) {
            return Ok(());
        }
        if self.holds() {
            self.queue.send(HAND_OVER)?;
        }
        let _ = Inbox::take_delivery_request(dir, target, block);
        Ok(())
    }

    fn holds(&self) -> bool {
        let Mailbox {
            dir, target, block, ..
        } = &self.mailbox;
        Inbox::has_held(dir, target, block)
    }

    /// Once the agent has exited: what no turn took waits again, for this session or another
    /// master.
    fn close(&self) -> Result<(), String> {
        let Mailbox {
            dir, target, block, ..
        } = &self.mailbox;
        let claimed = Inbox::claimed_by_in(dir, target, block).is_ok_and(|ids| !ids.is_empty());
        let withdrawn = if claimed || self.holds() {
            self.queue.withdraw().map(drop)
        } else {
            Ok(())
        };
        self.recover();
        withdrawn
    }

    fn recover(&self) {
        let Mailbox {
            dir, target, block, ..
        } = &self.mailbox;
        let _ = Inbox::recover_in(dir, target, block, Some(&self.transcript));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::fs;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::time::Duration;

    use rexomp_domain::inbox::{InboxMessage, MessageKind};
    use rexomp_store::inbox::{Inbox, InboxTarget, marker};
    use rexomp_store::paths::StateDir;

    use super::{Delivery, HAND_OVER, Queue};
    use crate::cli::mailbox::Pane;

    #[derive(Default)]
    struct FakeQueue {
        items: RefCell<Vec<String>>,
        /// Fails the next sends; `true` still queues the message, as a timeout may.
        failing: Cell<Option<bool>>,
        starting: Cell<bool>,
        stuck: Cell<bool>,
    }

    impl Queue for FakeQueue {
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
                block: "b".to_owned(),
                role: "master".to_owned(),
                slug: None,
            };
            let fixture = Fixture {
                delivery: Delivery {
                    mailbox: pane.mailbox().unwrap(),
                    transcript: transcript.clone(),
                    queue: FakeQueue::default(),
                },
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
        let fixture = Fixture::new(&["1", "2"]);
        fixture.delivery.open(false);
        fixture.delivery.deliver().unwrap();
        fixture.delivery.deliver().unwrap();
        let queued = fixture.queued();
        assert_eq!(queued.len(), 2);
        assert!(queued[0].starts_with(&marker("1")) && queued[1].starts_with(&marker("2")));
        assert_eq!(fixture.states(), (ids(&[]), ids(&["1", "2"]), ids(&[]), 0));

        // The hook of ping 1 failed, but its turn is in the transcript.
        fs::write(&fixture.transcript, &queued[0]).unwrap();
        fixture.delivery.deliver().unwrap();
        assert_eq!(fixture.states(), (ids(&[]), ids(&["2"]), ids(&[]), 1));
    }

    #[test]
    fn a_refused_ping_waits_for_the_next_sweep_and_one_queued_despite_an_error_does_not() {
        let fixture = Fixture::new(&["1"]);
        fixture.delivery.queue.failing.set(Some(false));
        assert!(fixture.delivery.deliver().is_err());
        assert_eq!(fixture.states(), (ids(&["1"]), ids(&[]), ids(&[]), 0));

        fixture.delivery.queue.failing.set(Some(true));
        assert_eq!(fixture.delivery.deliver(), Ok(()));
        assert_eq!(fixture.states(), (ids(&[]), ids(&["1"]), ids(&[]), 0));
        assert_eq!(fixture.queued().len(), 1);
    }

    #[test]
    fn what_waits_at_open_is_held_until_the_dashboard_asks_for_it() {
        let fixture = Fixture::new(&["1"]);
        fixture.delivery.open(true);
        fixture.post("2");
        fixture.delivery.deliver().unwrap();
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
        assert!(fixture.delivery.deliver().is_err());
        fixture.delivery.queue.failing.set(None);
        fixture.delivery.deliver().unwrap();
        fixture.delivery.deliver().unwrap();
        assert_eq!(fixture.queued()[1..], [HAND_OVER]);
    }

    #[test]
    fn a_restart_neither_loses_nor_repeats_a_queued_ping() {
        let fixture = Fixture::new(&["ran", "waits"]);
        fixture.delivery.deliver().unwrap();
        fs::write(&fixture.transcript, marker("ran")).unwrap();
        fixture.delivery.close().unwrap();
        assert!(fixture.queued().is_empty());
        assert_eq!(fixture.states(), (ids(&["waits"]), ids(&[]), ids(&[]), 1));

        // Killed instead of closed: the claim is still there when the session opens again.
        fixture.delivery.deliver().unwrap();
        fixture.delivery.queue.withdraw().unwrap();
        fixture.delivery.open(true);
        assert_eq!(fixture.states(), (ids(&[]), ids(&[]), ids(&["waits"]), 1));
        fixture.delivery.close().unwrap();
        assert_eq!(fixture.states(), (ids(&["waits"]), ids(&[]), ids(&[]), 1));
    }

    #[test]
    fn a_ping_stays_with_every_reader_until_the_agent_can_take_it() {
        let fixture = Fixture::new(&["1"]);
        fixture.delivery.queue.starting.set(true);
        fixture.delivery.deliver().unwrap();
        assert_eq!(fixture.states(), (ids(&["1"]), ids(&[]), ids(&[]), 0));
        fixture.delivery.queue.starting.set(false);
        fixture.delivery.deliver().unwrap();
        assert_eq!(fixture.states(), (ids(&[]), ids(&["1"]), ids(&[]), 0));
    }

    #[test]
    fn what_an_interrupted_turn_left_queued_is_sent_again_once() {
        let fixture = Fixture::new(&["1-ran", "2-left"]);
        fixture.delivery.deliver().unwrap();
        // The agent took "ran" out of its queue, and its transcript shows it only later.
        fixture.delivery.queue.items.borrow_mut().remove(0);
        fixture.delivery.queue.stuck.set(true);
        fixture.delivery.deliver().unwrap();
        assert_eq!(fixture.queued().len(), 1);
        assert!(fixture.queued()[0].starts_with(&marker("2-left")));
        assert_eq!(
            fixture.states(),
            (ids(&[]), ids(&["1-ran", "2-left"]), ids(&[]), 0)
        );
    }
}
