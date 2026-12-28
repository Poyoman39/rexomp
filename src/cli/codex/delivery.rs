//! Pings through Codex's own queue: claimed here, queued on the session, marked done by the hook
//! of the turn they start (§6.4). Codex keeps its queue on disk, so what a session left queued is
//! withdrawn before it opens again: a ping is queued or waiting, never both.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use rexomp_exec::{Cmd, Runner, System};
use rexomp_store::inbox::{Inbox, marker};

use super::server::{Queued, Server};
use crate::cli::mailbox::Mailbox;

const PING: &str = "REXOMP-PING ";
/// Starts the turn whose hook hands over the held pings.
const HAND_OVER: &str = "Handle the waiting rexomp messages (REXOMP-PING).";
const QUEUE: Duration = Duration::from_secs(20);

pub(super) enum Event {
    Wake,
    /// The held pings changed: the dashboard may have asked for them.
    Held,
    Stop,
}

pub(super) trait Queue {
    fn send(&self, text: &str) -> Result<(), String>;
    fn list(&self) -> Result<Vec<Queued>, String>;
    /// Takes back every message rexomp queued.
    fn withdraw(&self) -> Result<(), String>;
}

pub(super) struct CodexQueue {
    pub(super) codex: PathBuf,
    pub(super) cwd: PathBuf,
    pub(super) thread: String,
}

impl CodexQueue {
    fn server(&self) -> Result<Server, String> {
        Server::launch(&self.codex, &[], &self.cwd)
    }

    pub(super) fn withdraw_with(server: &mut Server, thread: &str) -> Result<(), String> {
        server
            .queued(thread)?
            .iter()
            .filter(|item| item.text.starts_with(PING) || item.text == HAND_OVER)
            .try_for_each(|item| server.unqueue(thread, &item.id))
    }
}

impl Queue for CodexQueue {
    /// Not through [`Server`]: when Codex's shared server runs, only `codex queue` goes to it.
    fn send(&self, text: &str) -> Result<(), String> {
        let cmd = Cmd::new(&self.codex, QUEUE)
            .args(["queue", "--thread", &self.thread])
            .arg(format!("--message={text}"))
            .cwd(&self.cwd);
        match System.run(&cmd) {
            Ok(output) if output.success() => Ok(()),
            Ok(output) => Err(format!("codex queue: {}", output.stderr.trim())),
            Err(error) => Err(error.to_string()),
        }
    }

    fn list(&self) -> Result<Vec<Queued>, String> {
        self.server()?.queued(&self.thread)
    }

    fn withdraw(&self) -> Result<(), String> {
        Self::withdraw_with(&mut self.server()?, &self.thread)
    }
}

pub(super) struct Delivery<Q> {
    pub(super) mailbox: Mailbox,
    pub(super) rollout: PathBuf,
    pub(super) queue: Q,
}

impl<Q: Queue> Delivery<Q> {
    /// Before Codex opens a session with nothing of rexomp's queued. `hold` parks what waits for
    /// the first turn instead of starting one.
    pub(super) fn open(&self, hold: bool) {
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

    /// Watches the pings [`Self::open`] held for the dashboard's "deliver now". Nothing is held
    /// later, so there is nothing to watch without one; a watch that fails leaves the sweep.
    pub(super) fn watch(&self, events: Sender<Event>) -> Option<RecommendedWatcher> {
        let Mailbox {
            dir, target, block, ..
        } = &self.mailbox;
        let held = Inbox::held_dir(dir, target, block)
            .ok()
            .filter(|_| self.holds())?;
        let mut watcher = notify::recommended_watcher(move |_| {
            let _ = events.send(Event::Held);
        })
        .ok()?;
        watcher.watch(&held, RecursiveMode::NonRecursive).ok()?;
        Some(watcher)
    }

    pub(super) fn run(&self, events: &Receiver<Event>, log: impl Fn(&str)) {
        loop {
            let result = match events.recv() {
                Ok(Event::Wake) => self.deliver(),
                Ok(Event::Held) => self.hand_over(),
                Ok(Event::Stop) | Err(_) => return,
            };
            if let Err(error) = result {
                log(&error);
            }
        }
    }

    /// Queues every waiting ping. One Codex refuses goes back, and the next sweep tries again.
    fn deliver(&self) -> Result<(), String> {
        let Mailbox {
            dir, target, block, ..
        } = &self.mailbox;
        // A hook that failed left its ping claimed.
        let _ = Inbox::settle_in(dir, target, block, &self.rollout);
        self.hand_over()?;
        while let Some((text, id)) = self.mailbox.claim() {
            let Err(error) = self.queue.send(&text) else {
                continue;
            };
            let marker = marker(&id);
            let queued = self
                .queue
                .list()
                .is_ok_and(|items| items.iter().any(|item| item.text.starts_with(&marker)));
            if !queued {
                self.mailbox.release(&id);
                return Err(error);
            }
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

    /// Once Codex has exited: what no turn took waits again, for this session or another master.
    pub(super) fn close(&self) -> Result<(), String> {
        let Mailbox {
            dir, target, block, ..
        } = &self.mailbox;
        let claimed = Inbox::claimed_by_in(dir, target, block).is_ok_and(|ids| !ids.is_empty());
        let withdrawn = if claimed || self.holds() {
            self.queue.withdraw()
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
        let _ = Inbox::recover_in(dir, target, block, Some(&self.rollout));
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

    use super::{Delivery, HAND_OVER, Queue, Queued};
    use crate::cli::mailbox::Pane;

    #[derive(Default)]
    struct FakeQueue {
        items: RefCell<Vec<String>>,
        /// Fails the next sends; `true` still queues the message, as a timeout may.
        failing: Cell<Option<bool>>,
    }

    impl Queue for FakeQueue {
        fn send(&self, text: &str) -> Result<(), String> {
            let failing = self.failing.get();
            if failing != Some(false) {
                self.items.borrow_mut().push(text.to_owned());
            }
            failing.map_or(Ok(()), |_| Err("refused".to_owned()))
        }

        fn list(&self) -> Result<Vec<Queued>, String> {
            let items = self.items.borrow();
            Ok(items
                .iter()
                .map(|text| Queued {
                    id: String::new(),
                    text: text.clone(),
                })
                .collect())
        }

        fn withdraw(&self) -> Result<(), String> {
            self.items.borrow_mut().clear();
            Ok(())
        }
    }

    struct Fixture {
        _tmp: tempfile::TempDir,
        dir: StateDir,
        rollout: PathBuf,
        delivery: Delivery<FakeQueue>,
    }

    const MASTERS: InboxTarget = InboxTarget::Masters;

    impl Fixture {
        fn new(waiting: &[&str]) -> Fixture {
            let tmp = tempfile::tempdir().unwrap();
            let dir = StateDir::new(tmp.path().join("s"));
            dir.create().unwrap();
            let rollout = tmp.path().join("rollout.jsonl");
            fs::write(&rollout, "").unwrap();
            let pane = Pane {
                dir: dir.clone(),
                block: "b".to_owned(),
                role: "master".to_owned(),
                slug: None,
            };
            let fixture = Fixture {
                delivery: Delivery {
                    mailbox: pane.mailbox().unwrap(),
                    rollout: rollout.clone(),
                    queue: FakeQueue::default(),
                },
                _tmp: tmp,
                dir,
                rollout,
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

        // The hook of ping 1 failed, but its turn is in the rollout.
        fs::write(&fixture.rollout, &queued[0]).unwrap();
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
        assert!(fixture.delivery.hand_over().is_err());
        fixture.delivery.queue.failing.set(None);
        fixture.delivery.hand_over().unwrap();
        fixture.delivery.hand_over().unwrap();
        assert_eq!(fixture.queued()[1..], [HAND_OVER]);
    }

    #[test]
    fn a_restart_neither_loses_nor_repeats_a_queued_ping() {
        let fixture = Fixture::new(&["ran", "waits"]);
        fixture.delivery.deliver().unwrap();
        fs::write(&fixture.rollout, marker("ran")).unwrap();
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
}
