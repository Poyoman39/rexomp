use std::time::{Duration, Instant};

use rexomp_domain::calendar::Utc;
use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::layout::Layout;
use rexomp_domain::ops::{ClientInfo, ClientKind, Intent, Op, Reducer};
use rexomp_domain::state::{Pane, PaneKind, PaneState, State, Sub, SubCaller, SubStatus};
use rexomp_memory::Kit;
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;
use serde_json::json;

use super::{ERROR_SETTLE, Now, SETTLE, Subs};
use crate::server::Hub;

const MASTER: &str = "block:master";
const T0: u64 = 1_764_547_200_000;
const KEEP: u64 = Layout::CLOSE_MS;

/// The core's loop without Rex: ops are applied as soon as a step asks for them.
struct World {
    _tmp: tempfile::TempDir,
    dir: StateDir,
    state: State,
    hub: Hub,
    subs: Subs,
    start: Instant,
    /// Milliseconds since `T0`.
    now: u64,
    closed: Vec<String>,
    /// What Rex answers when it is asked, and how often it was.
    in_window: bool,
    looks: usize,
    asked: Vec<String>,
}

impl World {
    fn new() -> World {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        World {
            _tmp: tmp,
            dir,
            state: State::default(),
            hub: Hub::default(),
            subs: Subs::default(),
            start: Instant::now(),
            now: 0,
            closed: Vec::new(),
            in_window: false,
            looks: 0,
            asked: Vec::new(),
        }
    }

    fn apply(&mut self, kind: ClientKind, op: Op) {
        self.now += 1;
        let intent = Intent {
            id: OpId::next(T0 + self.now, 0, None),
            at: T0 + self.now,
            client: ClientInfo {
                kind,
                pid: 1,
                role: None,
                block: None,
            },
            op,
        };
        Reducer::reduce(&mut self.state, &intent, &Kit).unwrap();
    }

    fn step_once(&mut self) -> Vec<Op> {
        let now = Now {
            at: self.start + Duration::from_millis(self.now),
            millis: T0 + self.now,
        };
        let step = self.subs.step(&self.dir, &self.state, &self.hub, &now);
        self.closed.extend(step.close);
        self.looks += step.look.len();
        self.asked = step.look;
        step.ops
    }

    /// Steps until nothing is left to do, as the loop does.
    fn step(&mut self) {
        for _ in 0..5 {
            let ops = self.step_once();
            let asked = std::mem::take(&mut self.asked);
            if ops.is_empty() && asked.is_empty() {
                return;
            }
            for block in asked {
                self.subs.looked(block, Some(self.in_window), T0 + self.now);
            }
            for op in ops {
                self.apply(ClientKind::Core, op);
            }
        }
        panic!("the steps do not converge");
    }

    fn settle(&mut self) {
        self.step();
        self.now += u64::try_from(SETTLE.as_millis()).unwrap();
        self.step();
    }

    fn start(&mut self, id: &str, caller: &str, slug: Option<&str>) {
        let sub = Sub {
            id: id.to_owned(),
            name: "coder".to_owned(),
            title: Some("Fix it".to_owned()),
            caller: SubCaller {
                block: caller.to_owned(),
                role: slug.map_or("master", |_| "rexomp_tab").to_owned(),
                slug: slug.map(str::to_owned),
            },
            agent: "omp".to_owned(),
            model: None,
            effort: None,
            write: true,
            cwd: "/r".to_owned(),
            rex_session: "session:s".to_owned(),
            block: None,
            status: SubStatus::Starting,
            session: None,
            transcript: Some(self.transcript(id)),
            started_at: T0 + self.now,
            resumed_at: None,
            ended_at: None,
            answer: None,
        };
        self.apply(ClientKind::Cli, Op::SubStarted { sub: Box::new(sub) });
        let block = Op::SubBlockSet {
            id: id.to_owned(),
            block: Some(format!("block:{id}")),
        };
        self.apply(ClientKind::Cli, block);
    }

    fn transcript(&self, id: &str) -> String {
        self.dir
            .path()
            .join(format!("{id}.jsonl"))
            .display()
            .to_string()
    }

    fn time(&self) -> String {
        let utc = Utc::from_millis(T0 + self.now);
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            utc.year, utc.month, utc.day, utc.hour, utc.minute, utc.second, utc.millis
        )
    }

    fn says(&mut self, id: &str, text: &str) {
        let line = json!({"type": "message", "timestamp": self.time(), "message": {
            "role": "assistant", "content": [{"type": "text", "text": text}]}});
        std::fs::write(self.transcript(id), format!("{line}\n")).unwrap();
    }

    /// Rex hears `state` from the sub, as its own record or as the job `job`'s.
    fn reports(&mut self, id: &str, job: &str, state: &str) {
        self.now += 1;
        let record =
            json!({"id": job, "state": state, "msg": "Which file?", "updated_at": self.time()});
        self.hub.set_status(
            &format!("block:{id}"),
            job.to_owned(),
            json!({"record": record}),
        );
    }

    fn finishes(&mut self, id: &str, text: &str) {
        self.reports(id, "", "working");
        self.step();
        self.says(id, text);
        self.reports(id, "", "done");
        self.settle();
    }

    fn set(&mut self, id: &str, status: SubStatus) {
        let op = Op::SubStatusSet {
            id: id.to_owned(),
            status,
            answer: None,
        };
        self.apply(ClientKind::Cli, op);
    }

    fn status(&self, id: &str) -> SubStatus {
        self.state.subs[id].status
    }

    fn pings(&self, target: &InboxTarget) -> Vec<String> {
        let mut pings: Vec<InboxMessage> = Inbox::newest_in(&self.dir, target).unwrap().collect();
        pings.reverse();
        assert!(
            pings
                .iter()
                .all(|ping| ping.from.starts_with("coder \"Fix it\" ("))
        );
        pings.into_iter().map(|ping| ping.text).collect()
    }

    fn master_pings(&self) -> Vec<String> {
        self.pings(&InboxTarget::Agent(MASTER.to_owned()))
    }
}

#[test]
fn an_answer_goes_to_its_file_and_once_to_its_caller_alone() {
    let mut world = World::new();
    world.start("a", MASTER, None);
    world.start("b", MASTER, None);
    world.start("other", "block:another master", None);
    world.finishes("a", "Fixed  the\nbug.");
    // The same state again, as Rex repeats an event or its records are read again.
    world.reports("a", "", "done");
    world.settle();

    let file = world.dir.sub("a").join("answer.md");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "Fixed  the\nbug.\n"
    );
    let sub = &world.state.subs["a"];
    assert_eq!(
        (sub.status, sub.answer.as_deref()),
        (SubStatus::Done, Some("subs/a/answer.md"))
    );
    let expected = format!("Fixed the bug. ({}). 1 still running.", file.display());
    assert_eq!(world.master_pings(), [expected]);
    let another = InboxTarget::Agent("block:another master".to_owned());
    assert!(world.pings(&another).is_empty());
    assert!(world.pings(&InboxTarget::Masters).is_empty());
    assert!(world.closed.is_empty(), "it stays open for a follow-up");
}

#[test]
fn done_with_a_job_still_working_or_a_message_on_its_way_is_not_an_end() {
    let mut world = World::new();
    world.start("a", MASTER, None);
    world.reports("a", "jobs/test", "working");
    world.finishes("a", "Tests are running.");
    assert_eq!(world.status("a"), SubStatus::Working);

    // The job ends and the agent wakes for its result: still the same turn.
    world
        .hub
        .remove_status("block:a", &["jobs/test".to_owned()]);
    world.step();
    world.reports("a", "", "working");
    world.settle();
    assert_eq!(world.status("a"), SubStatus::Working);

    let inbox = InboxTarget::Sub("a".to_owned());
    let message = InboxMessage {
        id: "01".to_owned(),
        kind: MessageKind::Tell,
        from: InboxMessage::CALLER.to_owned(),
        text: "and the docs".to_owned(),
        reference: None,
    };
    Inbox::post_to(&world.dir, &inbox, &message).unwrap();
    world.finishes("a", "Tests pass.");
    assert!(world.master_pings().is_empty());
    Inbox::deliver_in(&world.dir, &inbox, "block:a", |_| Ok(())).unwrap();
    world.finishes("a", "Docs done.");
    assert_eq!(world.master_pings().len(), 1);
    assert!(world.master_pings()[0].starts_with("Docs done."));
}

#[test]
fn a_core_that_died_after_the_answer_or_after_the_ping_pings_once() {
    let mut world = World::new();
    world.start("a", MASTER, None);
    world.reports("a", "", "working");
    world.step();
    world.says("a", "Done.");
    world.reports("a", "", "done");
    let mut lost = Vec::new();
    for _ in 0..2 {
        // Each core dies before its ops are applied, and the next one knows only the records.
        world.subs = Subs::default();
        world.step_once();
        world.now += 2_000;
        lost.push(world.step_once());
        // Its caller took the ping meanwhile.
        let inbox = InboxTarget::Agent(MASTER.to_owned());
        Inbox::deliver_in(&world.dir, &inbox, MASTER, |_| Ok(())).unwrap();
    }
    assert_eq!(lost[0], lost[1]);
    assert_eq!(world.status("a"), SubStatus::Working);
    world.subs = Subs::default();
    world.settle();
    assert_eq!(world.status("a"), SubStatus::Done);
    assert_eq!(world.master_pings().len(), 1);
}

#[test]
fn a_follow_up_is_a_new_turn_with_its_own_answer() {
    let mut world = World::new();
    world.start("a", MASTER, None);
    world.finishes("a", "First.");
    world.now += 5_000;
    world.set("a", SubStatus::Working);
    // Until it wakes, Rex still shows the end of the turn before.
    world.settle();
    assert_eq!(world.status("a"), SubStatus::Working);
    world.finishes("a", "Second.");
    let pings = world.master_pings();
    assert_eq!(pings.len(), 2);
    assert!(pings[1].starts_with("Second."), "{pings:?}");
}

#[test]
fn a_question_is_pinged_once_per_blocked_period() {
    let mut world = World::new();
    world.start("a", MASTER, None);
    for _ in 0..2 {
        world.reports("a", "", "blocked");
        world.step();
        world.reports("a", "", "blocked");
        world.settle();
        assert_eq!(world.status("a"), SubStatus::Blocked);
        world.reports("a", "", "working");
        world.step();
        assert_eq!(world.status("a"), SubStatus::Working);
    }
    let pings = world.master_pings();
    assert_eq!(pings.len(), 2);
    assert!(pings[0].contains("Which file?") && pings[0].contains("rexomp sub show a"));
}

#[test]
fn a_sub_that_dies_and_one_that_is_stopped_are_each_told_once() {
    let mut world = World::new();
    world.start("dead", MASTER, None);
    world.start("stopped", MASTER, None);
    world.reports("dead", "", "working");
    world.subs.closed(["block:dead".to_owned()]);
    world.set("stopped", SubStatus::Stopped);
    world.settle();
    world.settle();
    assert_eq!(world.status("dead"), SubStatus::Failed);
    assert_eq!(world.closed, ["block:stopped"]);
    assert!(world.state.subs.values().all(|sub| sub.block.is_none()));
    let pings = world.master_pings();
    assert_eq!(pings.len(), 2, "{pings:?}");
    assert!(pings.iter().any(|ping| ping.starts_with("failed")));
    assert!(pings.iter().any(|ping| ping.starts_with("was stopped")));
}

#[test]
fn a_start_that_never_gets_its_block_fails() {
    let mut world = World::new();
    world.start("a", MASTER, None);
    world.state.subs.get_mut("a").unwrap().block = None;
    world.step();
    assert_eq!(world.status("a"), SubStatus::Starting);
    world.now += super::START + 1_000;
    world.step();
    assert_eq!(world.status("a"), SubStatus::Failed);
    assert_eq!(world.master_pings().len(), 1);
}

#[test]
fn a_closed_caller_stops_its_subs_and_loses_its_inbox() {
    let mut world = World::new();
    world.start("a", MASTER, None);
    world.start("finished", MASTER, None);
    world.finishes("finished", "Done.");
    world.start("tab", "block:w1", Some("w1"));
    world.start("kept", "block:another master", None);
    world
        .subs
        .closed([MASTER.to_owned(), "block:w1".to_owned()]);
    world.settle();

    world.closed.sort();
    assert_eq!(world.closed, ["block:a", "block:finished", "block:tab"]);
    assert_eq!(world.status("a"), SubStatus::Stopped);
    assert_eq!(world.status("finished"), SubStatus::Done);
    assert_eq!(world.status("kept"), SubStatus::Starting);
    let inbox = InboxTarget::Agent(MASTER.to_owned());
    assert!(!inbox.root(&world.dir).unwrap().exists());
    // A rexompTab may be respawned: it must not wait for that answer for ever.
    let tab = world.pings(&InboxTarget::Tab("w1".to_owned()));
    assert_eq!(tab.len(), 1);
    assert!(tab[0].starts_with("was stopped"), "{tab:?}");
}

#[test]
fn a_start_beyond_five_open_subs_closes_the_oldest_finished_one() {
    let mut world = World::new();
    for id in ["a", "b", "c", "d", "e"] {
        world.start(id, MASTER, None);
    }
    world.finishes("c", "C.");
    world.finishes("a", "A.");
    assert!(world.closed.is_empty());
    world.start("f", MASTER, None);
    world.step();
    assert_eq!(world.closed, ["block:c"]);
    assert_eq!(world.state.subs["c"].block, None);
    assert_eq!(world.master_pings().len(), 2);
}

/// A sub that finished, and when it closes, in the world's time.
fn finished() -> (World, u64) {
    let mut world = World::new();
    world.start("a", MASTER, None);
    world.finishes("a", "Done.");
    let end = world.state.subs["a"].ended_at.unwrap() - T0 + KEEP;
    (world, end)
}

fn step_at(world: &mut World, now: u64) {
    world.now = now;
    world.step();
}

#[test]
fn a_finished_sub_closes_15_s_after_its_end_and_keeps_its_record() {
    let (mut world, end) = finished();
    step_at(&mut world, end - 1);
    assert_eq!((world.looks, world.closed.len()), (0, 0));
    let due = world.subs.due().unwrap();
    assert_eq!(due, world.start + Duration::from_millis(end));
    step_at(&mut world, end);
    assert_eq!(world.closed, ["block:a"]);
    let sub = &world.state.subs["a"];
    assert_eq!((sub.status, &sub.block), (SubStatus::Done, &None));
    assert_eq!(world.master_pings().len(), 1);
    assert_eq!(world.subs.due(), None);
}

#[test]
fn a_new_core_closes_a_sub_past_its_time_only_once_rex_answered() {
    let (mut world, end) = finished();
    world.now = end + 1;
    world.subs = Subs::default();
    world.hub = Hub::default();
    for _ in 0..3 {
        assert!(world.step_once().is_empty());
        assert_eq!(world.subs.due(), None);
    }
    assert_eq!(world.looks, 1, "asked once");
    world
        .subs
        .looked("block:a".to_owned(), Some(false), T0 + world.now);
    world.step();
    assert_eq!(world.closed, ["block:a"]);
}

impl World {
    fn sweep(&mut self, in_window: bool) {
        let blocks = in_window
            .then(|| "block:a".to_owned())
            .into_iter()
            .collect();
        self.subs.swept(&self.state, &blocks, T0 + self.now);
        self.step();
    }

    fn show_beside(&mut self) {
        self.in_window = true;
        self.state.panes.push(Pane {
            pane_id: "p".to_owned(),
            block: "block:a".to_owned(),
            anchor: MASTER.to_owned(),
            col: None,
            kind: PaneKind::Sub,
            label: String::new(),
            key: None,
            rows: None,
            state: PaneState::Running,
            done_at: None,
            host_pid: None,
            runner_pid: None,
            child_pgid: None,
            owner_pid: None,
            created_at: 1,
        });
    }
}

#[test]
fn a_sub_in_its_own_tab_stays_without_asking_rex_again() {
    let (mut world, end) = finished();
    world.in_window = true;
    step_at(&mut world, end);
    assert!(world.closed.is_empty());
    // Sweeps come a little later than every 15 s, so after the time a finished pane has.
    for _ in 0..20 {
        world.now += KEEP + 40;
        world.step();
        world.sweep(true);
    }
    assert_eq!((world.looks, world.closed.len()), (1, 0));

    world.in_window = false;
    world.now += 5_000;
    world.sweep(false);
    let hidden_at = world.now;
    step_at(&mut world, hidden_at + KEEP - 1);
    assert!(world.closed.is_empty());
    step_at(&mut world, hidden_at + KEEP);
    assert_eq!(world.closed, ["block:a"]);
}

#[test]
fn a_finished_sub_shown_beside_its_caller_closes_on_time() {
    let (mut world, end) = finished();
    world.show_beside();
    world.sweep(true);
    step_at(&mut world, end - 1);
    assert!(world.closed.is_empty());
    step_at(&mut world, end);
    assert_eq!(world.closed, ["block:a"]);
}

#[test]
fn rex_that_does_not_answer_is_asked_again_15_s_later_only() {
    let (mut world, end) = finished();
    world.now = end;
    world.step_once();
    world
        .subs
        .looked("block:a".to_owned(), None, T0 + world.now);
    step_at(&mut world, end + KEEP - 1);
    assert_eq!((world.looks, world.closed.len()), (1, 0));
    step_at(&mut world, end + KEEP);
    assert_eq!((world.looks, world.closed.len()), (2, 1));
}

#[test]
fn an_agent_that_stopped_on_an_error_fails_with_one_ping_then_closes() {
    let wait = u64::try_from(ERROR_SETTLE.as_millis()).unwrap();
    let mut world = World::new();
    world.start("a", MASTER, None);
    world.reports("a", "", "working");
    world.step();
    world.reports("a", "", "error");
    let said = world.now;
    world.step();
    step_at(&mut world, said + wait - 1);
    assert_eq!(world.status("a"), SubStatus::Working);
    step_at(&mut world, said + wait);
    assert_eq!(world.status("a"), SubStatus::Failed);
    let pings = world.master_pings();
    assert_eq!(pings.len(), 1);
    assert!(
        pings[0].starts_with("failed: it stopped on an error: Which file?")
            && pings[0].contains("`rexomp sub send a \"…\"` retries it. 0 still running."),
        "{pings:?}"
    );

    let end = world.state.subs["a"].ended_at.unwrap() - T0 + KEEP;
    step_at(&mut world, end - 1);
    assert!(world.closed.is_empty());
    step_at(&mut world, end);
    assert_eq!(world.closed, ["block:a"]);
    // Its closed block is no second failure.
    world.subs.closed(["block:a".to_owned()]);
    world.step();
    assert_eq!(world.master_pings().len(), 1);
}

#[test]
fn an_agent_that_goes_on_after_an_error_did_not_fail() {
    let mut world = World::new();
    world.start("a", MASTER, None);
    for _ in 0..3 {
        world.reports("a", "", "error");
        world.step();
        world.now += 12_000;
        world.reports("a", "", "working");
        world.step();
    }
    world.finishes("a", "Done.");
    assert_eq!(world.status("a"), SubStatus::Done);
    let pings = world.master_pings();
    assert_eq!(pings.len(), 1);
    assert!(pings[0].starts_with("Done."), "{pings:?}");
}

#[test]
fn a_failed_sub_that_gets_a_message_retries_in_its_pane() {
    let mut world = World::new();
    world.start("a", MASTER, None);
    world.reports("a", "", "error");
    world.step();
    world.now += 15_000;
    world.step();
    world.now += 5_000;
    world.set("a", SubStatus::Working);
    // Rex still shows the error of the turn before.
    world.step();
    world.now += 20_000;
    world.step();
    assert_eq!(world.status("a"), SubStatus::Working);
    world.finishes("a", "Done.");
    assert_eq!(world.master_pings().len(), 2);
}

#[test]
fn a_sub_the_user_works_with_in_its_pane_stays() {
    for (job, state) in [("", "working"), ("", "blocked"), ("jobs/x", "working")] {
        let (mut world, end) = finished();
        world.now = end - 10;
        world.reports("a", job, state);
        step_at(&mut world, end + 1);
        assert!(world.closed.is_empty(), "{job} {state}");
        world.reports("a", job, "done");
        let over = world.now;
        step_at(&mut world, over + KEEP);
        assert_eq!(world.closed, ["block:a"], "{job} {state}");
        assert_eq!(world.master_pings().len(), 1);
    }
}

#[test]
fn a_sub_with_a_message_on_its_way_stays() {
    let (mut world, end) = finished();
    let inbox = InboxTarget::Sub("a".to_owned());
    let message = InboxMessage {
        id: "01".to_owned(),
        kind: MessageKind::Tell,
        from: InboxMessage::CALLER.to_owned(),
        text: "more".to_owned(),
        reference: None,
    };
    Inbox::post_to(&world.dir, &inbox, &message).unwrap();
    step_at(&mut world, end + KEEP);
    assert!(world.closed.is_empty() && world.looks == 0);
}

#[test]
fn a_follow_up_counts_from_its_own_end() {
    let (mut world, end) = finished();
    world.now = end - 5_000;
    world.set("a", SubStatus::Working);
    world.finishes("a", "More.");
    let second = world.state.subs["a"].ended_at.unwrap() - T0 + KEEP;
    step_at(&mut world, second - 1);
    assert!(world.closed.is_empty());
    step_at(&mut world, second);
    assert_eq!(world.closed, ["block:a"]);
}

#[test]
fn a_message_that_comes_first_keeps_the_block_open() {
    let (mut world, end) = finished();
    world.now = end;
    world.step_once();
    world
        .subs
        .looked("block:a".to_owned(), Some(false), T0 + world.now);
    let ops = world.step_once();
    assert_eq!(ops.len(), 1);
    world.set("a", SubStatus::Working);
    for op in ops {
        world.apply(ClientKind::Core, op);
    }
    world.step();
    assert!(world.closed.is_empty());
    assert_eq!(world.state.subs["a"].block.as_deref(), Some("block:a"));
    world.finishes("a", "More.");
    assert_eq!(world.master_pings().len(), 2);
}
