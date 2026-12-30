use proptest::prelude::*;

use std::collections::BTreeMap;

use super::{ClientInfo, ClientKind, Effect, Intent, Op, Reducer};
use crate::ids::OpId;
use crate::memory::MemoryKit;
use crate::state::{
    AgentDefaults, AgentProcess, Doc, Master, Pane, PaneKind, PaneState, Project, RexompTab,
    RexompTabStatus, SideAgent, State, Sub, SubCaller, SubStatus, TabPr,
};
use crate::wrap::{WrapResult, WrapStep};

/// Whole-text merge: clean only when one side kept the base, like a merge with one hunk.
struct FakeKit;

impl MemoryKit for FakeKit {
    fn merge(&self, base: &str, ours: &str, theirs: &str) -> Result<String, String> {
        match () {
            _ if ours == theirs || theirs == base => Ok(ours.to_owned()),
            _ if ours == base => Ok(theirs.to_owned()),
            _ => Err(format!("<<<<<<<\n{ours}=======\n{theirs}>>>>>>>\n")),
        }
    }

    fn rev(&self, content: &str) -> String {
        content.len().to_string()
    }

    fn index(&self, _: &State) -> String {
        String::new()
    }

    fn in_flight(&self, _: &[RexompTab]) -> String {
        String::new()
    }

    fn done_week(&self, _: &str, _: &BTreeMap<String, String>) -> String {
        String::new()
    }
}

const KIT: FakeKit = FakeKit;

fn intent(n: u64, op: Op) -> Intent {
    Intent {
        id: OpId::next(n, 0, None),
        at: n,
        client: ClientInfo {
            kind: ClientKind::Cli,
            pid: 1,
            role: None,
            block: None,
        },
        op,
    }
}

fn project(id: &str) -> Project {
    Project {
        id: id.to_owned(),
        name: "p".to_owned(),
        root: "/p".to_owned(),
        created_at: 0,
        imported_from: None,
    }
}

fn master(id: &str, block: &str, active: u64) -> Master {
    Master {
        id: id.to_owned(),
        block: block.to_owned(),
        rex_session: "s".to_owned(),
        window: "w".to_owned(),
        pid: None,
        pid_started: None,
        session_file: None,
        agent: None,
        model: None,
        effort: None,
        defaults: None,
        started_at: 0,
        last_active_at: active,
        dashboard_block: None,
    }
}

fn rexomp_tab(slug: &str, status: RexompTabStatus) -> Box<RexompTab> {
    Box::new(RexompTab {
        slug: slug.to_owned(),
        kind: "feat".to_owned(),
        title: "T".to_owned(),
        branch: slug.to_owned(),
        base: "main".to_owned(),
        worktree: format!("/wt/{slug}"),
        location_policy: "sibling".to_owned(),
        rex_session: None,
        block: None,
        window: None,
        tab: None,
        status,
        model: None,
        effort: None,
        defaults: None,
        prepared: false,
        links: Vec::new(),
        session_file: None,
        agent: None,
        agent_process: None,
        created_at: 0,
        wrapped_at: None,
        result: None,
        spawned_by: None,
        wrap: None,
        branch_preexisting: false,
        parent: None,
        pr: None,
        in_place: false,
    })
}

fn pane(id: &str, state: PaneState) -> Pane {
    Pane {
        pane_id: id.to_owned(),
        block: format!("b-{id}"),
        anchor: "m".to_owned(),
        col: None,
        kind: PaneKind::Agent,
        label: id.to_owned(),
        key: None,
        rows: None,
        state,
        done_at: None,
        host_pid: None,
        runner_pid: None,
        child_pgid: None,
        owner_pid: None,
        created_at: 0,
    }
}

fn note(key: &str, text: &str) -> Op {
    Op::DebugNoteSet {
        key: key.to_owned(),
        text: text.to_owned(),
    }
}

#[test]
fn a_spawn_folded_again_is_a_no_op_but_another_spawn_of_an_active_slug_is_rejected() {
    let mut state = State::default();
    let first = intent(
        1,
        Op::RexompTabSpawned {
            rexomp_tab: rexomp_tab("a", RexompTabStatus::Active),
        },
    );
    assert_eq!(
        Reducer::reduce(&mut state, &first, &KIT),
        Ok(Effect::Changed)
    );
    assert_eq!(state.rexomp_tabs[0].spawned_by, Some(first.id));
    assert_eq!(
        Reducer::reduce(&mut state, &first, &KIT),
        Ok(Effect::Unchanged)
    );

    let before = state.clone();
    let second = intent(2, first.op.clone());
    let rejection = Reducer::reduce(&mut state, &second, &KIT).unwrap_err();
    assert!(rejection.reason.contains("already active"), "{rejection}");
    assert_eq!(state, before);
}

#[test]
fn a_wrapped_slug_can_be_spawned_again() {
    let mut state = State::default();
    let wrapped = Op::RexompTabSpawned {
        rexomp_tab: rexomp_tab("a", RexompTabStatus::Wrapped),
    };
    let again = Op::RexompTabSpawned {
        rexomp_tab: rexomp_tab("a", RexompTabStatus::Active),
    };
    Reducer::fold(&mut state, &[intent(1, wrapped), intent(2, again)], &KIT);
    assert_eq!(state.rexomp_tabs.len(), 1);
    assert_eq!(state.rexomp_tabs[0].status, RexompTabStatus::Active);
}

#[test]
fn a_second_master_start_in_the_same_block_is_a_no_op() {
    let mut state = State::default();
    let ops = [
        intent(
            1,
            Op::MasterStarted {
                master: master("m1", "b", 0),
            },
        ),
        intent(
            2,
            Op::MasterStarted {
                master: master("m2", "b", 0),
            },
        ),
    ];
    Reducer::fold(&mut state, &ops, &KIT);
    assert_eq!(state.masters, vec![master("m1", "b", 0)]);
}

#[test]
fn a_session_s_report_keeps_the_launch_s_agent_and_settings_and_a_new_launch_replaces_them() {
    let mut state = State::default();
    let claude = Master {
        agent: Some("claude".to_owned()),
        model: Some("opus".to_owned()),
        effort: Some("high".to_owned()),
        defaults: Some(AgentDefaults::default()),
        ..master("m", "b", 0)
    };
    let ops = [
        intent(1, Op::MasterStarted { master: claude }),
        intent(
            2,
            Op::MasterStarted {
                master: master("m", "b", 5),
            },
        ),
    ];
    Reducer::fold(&mut state, &ops, &KIT);
    assert_eq!(state.masters[0].agent.as_deref(), Some("claude"));
    assert_eq!(state.masters[0].model.as_deref(), Some("opus"));
    assert_eq!(state.masters[0].effort.as_deref(), Some("high"));
    assert_eq!(state.masters[0].defaults, Some(AgentDefaults::default()));
    assert_eq!(state.masters[0].last_active_at, 5);
    let plain = Master {
        agent: Some("claude".to_owned()),
        ..master("m", "b", 6)
    };
    let again = [intent(3, Op::MasterStarted { master: plain })];
    Reducer::fold(&mut state, &again, &KIT);
    assert_eq!(state.masters[0].model, None);
}

#[test]
fn master_activity_never_goes_back_in_time() {
    let mut state = State::default();
    let ops = [
        intent(
            1,
            Op::MasterStarted {
                master: master("m", "b", 0),
            },
        ),
        intent(
            2,
            Op::MasterActive {
                id: "m".to_owned(),
                at: 9,
            },
        ),
        intent(
            3,
            Op::MasterActive {
                id: "m".to_owned(),
                at: 4,
            },
        ),
    ];
    Reducer::fold(&mut state, &ops, &KIT);
    assert_eq!(state.masters[0].last_active_at, 9);
}

#[test]
fn removing_a_missing_note_is_rejected_and_fold_skips_it() {
    let mut state = State::default();
    let ops = [
        intent(
            1,
            Op::DebugNoteRemoved {
                key: "k".to_owned(),
            },
        ),
        intent(2, note("k", "v")),
    ];
    Reducer::fold(&mut state, &ops, &KIT);
    assert_eq!(state.debug_notes.get("k").map(String::as_str), Some("v"));
}

#[test]
fn fold_applies_in_id_order_whatever_the_listing_order() {
    let mut state = State::default();
    Reducer::fold(
        &mut state,
        &[intent(2, note("k", "late")), intent(1, note("k", "early"))],
        &KIT,
    );
    assert_eq!(state.debug_notes.get("k").map(String::as_str), Some("late"));
}

#[test]
fn ops_serialize_with_a_type_tag() {
    let json = serde_json::to_value(note("k", "v")).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"type": "DebugNoteSet", "key": "k", "text": "v"})
    );
}

fn put(path: &str, base: Option<&str>, content: &str) -> Op {
    Op::MemoryPut {
        path: path.to_owned(),
        base: base.map(str::to_owned),
        content: content.to_owned(),
    }
}

#[test]
fn a_put_on_a_moved_base_merges_or_is_kept_aside_as_a_conflict() {
    let mut state = State::default();
    Reducer::fold(&mut state, &[intent(1, put("k.md", None, "v1"))], &KIT);
    // Another writer changed the file since our base; one side kept the base: clean merge.
    let ours = intent(2, put("k.md", Some("v1"), "v2"));
    let same_base = intent(3, put("k.md", Some("v1"), "v1"));
    Reducer::fold(&mut state, &[ours, same_base], &KIT);
    assert_eq!(state.memory["k.md"], "v2");

    let before = state.clone();
    let losing = intent(4, put("k.md", Some("v1"), "v3"));
    let rejection = Reducer::reduce(&mut state, &losing, &KIT).unwrap_err();
    let conflict = rejection.conflict.unwrap();
    assert_eq!(
        (conflict.path.as_str(), conflict.content.as_str()),
        ("k.md", "v3")
    );
    assert_eq!(state, before);
}

#[test]
fn a_removal_on_a_stale_base_is_rejected_and_a_move_folds_once() {
    let mut state = State::default();
    Reducer::fold(&mut state, &[intent(1, put("a.md", None, "v1"))], &KIT);
    let stale = Op::MemoryRemoved {
        path: "a.md".to_owned(),
        base: "v0".to_owned(),
    };
    assert!(Reducer::reduce(&mut state, &intent(2, stale), &KIT).is_err());

    let moved = intent(
        3,
        Op::MemoryMoved {
            from: "a.md".to_owned(),
            to: "b.md".to_owned(),
        },
    );
    assert_eq!(
        Reducer::reduce(&mut state, &moved, &KIT),
        Ok(Effect::Changed)
    );
    assert_eq!(
        Reducer::reduce(&mut state, &moved, &KIT),
        Ok(Effect::Unchanged)
    );
    assert_eq!(state.memory.keys().collect::<Vec<_>>(), ["b.md"]);
}

fn sub(id: &str, caller: &str, at: u64) -> Op {
    Op::SubStarted {
        sub: Box::new(Sub {
            id: id.to_owned(),
            name: "coder".to_owned(),
            title: None,
            caller: SubCaller {
                block: caller.to_owned(),
                role: "master".to_owned(),
                slug: None,
            },
            agent: "omp".to_owned(),
            model: None,
            effort: None,
            write: true,
            cwd: "/r".to_owned(),
            rex_session: "s".to_owned(),
            block: None,
            status: SubStatus::Starting,
            session: None,
            transcript: None,
            started_at: at,
            resumed_at: None,
            ended_at: None,
            answer: None,
        }),
    }
}

fn sub_status(id: &str, status: SubStatus) -> Op {
    Op::SubStatusSet {
        id: id.to_owned(),
        status,
        answer: None,
    }
}

#[test]
fn a_caller_has_at_most_five_running_subs_also_when_starts_race() {
    let mut state = State::default();
    // Six starts whose clients each saw at most four running before.
    let starts: Vec<Intent> = (1..=6)
        .map(|n| intent(n, sub(&format!("s{n}"), "caller", n)))
        .collect();
    let results: Vec<bool> = starts
        .iter()
        .map(|start| Reducer::reduce(&mut state, start, &KIT).is_ok())
        .collect();
    assert_eq!(results, [true, true, true, true, true, false]);
    let mut reduce = |n, op| Reducer::reduce(&mut state, &intent(n, op), &KIT);
    assert!(reduce(7, sub("other", "another caller", 7)).is_ok());

    let open = Op::SubBlockSet {
        id: "s1".to_owned(),
        block: Some("b1".to_owned()),
    };
    assert!(reduce(7, open).is_ok());
    // An end makes room; a message to that finished one then counts like a start.
    assert!(reduce(8, sub_status("s1", SubStatus::Done)).is_ok());
    assert!(reduce(9, sub("s6", "caller", 9)).is_ok());
    let over = reduce(10, sub_status("s1", SubStatus::Working)).unwrap_err();
    assert_eq!(over.reason, "5 running, wait for a ping");
    assert!(reduce(11, sub_status("s2", SubStatus::Stopped)).is_ok());
    assert!(reduce(12, sub_status("s1", SubStatus::Working)).is_ok());
    let resumed = &state.subs["s1"];
    assert_eq!((resumed.turn_started_at(), resumed.ended_at), (12, None));
}

#[test]
fn a_message_racing_the_close_of_a_finished_sub_wins_or_is_refused() {
    let block = |n, block: Option<&str>| {
        let op = Op::SubBlockSet {
            id: "s1".to_owned(),
            block: block.map(str::to_owned),
        };
        let mut set = intent(n, op);
        set.client.kind = ClientKind::Core;
        set
    };
    let wake = |n| intent(n, sub_status("s1", SubStatus::Working));
    let mut done = State::default();
    let ops = [
        intent(1, sub("s1", "caller", 1)),
        block(2, Some("b1")),
        intent(3, sub_status("s1", SubStatus::Done)),
    ];
    Reducer::fold(&mut done, &ops, &KIT);

    let mut state = done.clone();
    Reducer::fold(&mut state, &[wake(4), block(5, None)], &KIT);
    let woken = &state.subs["s1"];
    assert_eq!(
        (woken.status, woken.block.as_deref()),
        (SubStatus::Working, Some("b1"))
    );

    let mut state = done;
    Reducer::fold(&mut state, &[block(4, None)], &KIT);
    assert!(Reducer::reduce(&mut state, &wake(5), &KIT).is_err());
    assert_eq!(state.subs["s1"].status, SubStatus::Done);
}

#[test]
fn a_finished_sub_is_put_back_even_when_its_caller_has_no_room() {
    let mut state = State::default();
    let starts: Vec<Intent> = (1..=5)
        .map(|n| intent(n, sub(&format!("s{n}"), "caller", n)))
        .collect();
    Reducer::fold(&mut state, &starts, &KIT);
    let Op::SubStarted { sub: mut finished } = sub("old", "caller", 1) else {
        unreachable!()
    };
    finished.status = SubStatus::Done;
    let back = intent(6, Op::SubStarted { sub: finished });
    assert_eq!(
        Reducer::reduce(&mut state, &back, &KIT),
        Ok(Effect::Changed)
    );
    assert_eq!(state.running_subs("caller").count(), 5);
}

#[test]
fn a_sub_starts_no_sub_whatever_role_it_claims() {
    let mut state = State::default();
    let block = Op::SubBlockSet {
        id: "s1".to_owned(),
        block: Some("sub block".to_owned()),
    };
    Reducer::fold(
        &mut state,
        &[intent(1, sub("s1", "caller", 1)), intent(2, block)],
        &KIT,
    );
    let nested = intent(3, sub("s2", "sub block", 3));
    assert!(Reducer::reduce(&mut state, &nested, &KIT).is_err());
}

#[test]
fn what_the_core_saw_before_a_sub_was_stopped_does_not_wake_it() {
    let mut state = State::default();
    let mut late = intent(3, sub_status("s1", SubStatus::Working));
    late.client.kind = ClientKind::Core;
    let ops = [
        intent(1, sub("s1", "caller", 1)),
        intent(2, sub_status("s1", SubStatus::Stopped)),
        late,
        intent(4, sub_status("s1", SubStatus::Done)),
    ];
    Reducer::fold(&mut state, &ops, &KIT);
    let sub = &state.subs["s1"];
    assert_eq!((sub.status, sub.ended_at), (SubStatus::Stopped, Some(2)));
}

fn key() -> impl Strategy<Value = String> {
    prop_oneof![Just("a"), Just("b"), Just("c")].prop_map(str::to_owned)
}

fn op() -> BoxedStrategy<Op> {
    prop_oneof![state_op(), memory_op(), wrap_op(), sub_op()].boxed()
}

fn sub_op() -> impl Strategy<Value = Op> {
    let status = prop_oneof![
        Just(SubStatus::Working),
        Just(SubStatus::Blocked),
        Just(SubStatus::Done),
        Just(SubStatus::Stopped)
    ];
    prop_oneof![
        (key(), key(), 0..4u64).prop_map(|(id, caller, at)| sub(&id, &caller, at)),
        (key(), proptest::option::of(key())).prop_map(|(id, block)| Op::SubBlockSet { id, block }),
        (key(), proptest::option::of(key()), key()).prop_map(|(id, session, transcript)| {
            Op::SubTranscript {
                id,
                session,
                transcript,
            }
        }),
        (key(), status).prop_map(|(id, status)| sub_status(&id, status)),
        key().prop_map(|id| Op::SubRemoved { id }),
    ]
}

fn wrap_op() -> impl Strategy<Value = Op> {
    let result = prop_oneof![
        Just(WrapResult::Success),
        Just(WrapResult::Cancelled),
        Just(WrapResult::Error)
    ];
    let step = proptest::sample::select(WrapStep::ALL.to_vec());
    prop_oneof![
        (key(), key()).prop_map(|(slug, title)| Op::RexompTabRenamed {
            slug,
            kind: "Fix".to_owned(),
            title
        }),
        (key(), result.clone(), 0..4u64).prop_map(|(slug, result, at)| Op::WrapStarted {
            slug,
            result,
            at
        }),
        (key(), result.clone(), 0..4u64).prop_map(|(slug, result, at)| Op::WrapCommitted {
            slug,
            result,
            at
        }),
        (key(), step).prop_map(|(slug, step)| Op::WrapStepDone { slug, step }),
        (key(), key()).prop_map(|(slug, block)| Op::RexompTabRexTabClosed { slug, block }),
        (key(), key()).prop_map(|(slug, file)| Op::RexompTabTranscript { slug, file }),
        (key(), 1..3u32, proptest::option::of(0..4u64)).prop_map(|(slug, pid, started)| {
            Op::RexompTabAgent {
                slug,
                process: AgentProcess { pid, started },
            }
        }),
        (key(), key(), 0..4u64).prop_map(|(slug, url, number)| Op::RexompTabPr {
            slug,
            pr: TabPr { number, url }
        }),
        (key(), result, 0..4u64).prop_map(|(slug, result, at)| Op::RexompTabWrapped {
            slug,
            result,
            at
        }),
        (0..5u64).prop_map(|wrapped_before| Op::RexompTabsPruned { wrapped_before }),
    ]
}

fn text() -> impl Strategy<Value = String> {
    prop_oneof![Just("x"), Just("y"), Just("x\ny")].prop_map(str::to_owned)
}

fn memory_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (key(), proptest::option::of(text()), text()).prop_map(|(path, base, content)| put(
            &path,
            base.as_deref(),
            &content
        )),
        (key(), text()).prop_map(|(path, base)| Op::MemoryRemoved { path, base }),
        (key(), key()).prop_map(|(from, to)| Op::MemoryMoved { from, to }),
        (key(), key(), text()).prop_map(|(week, slug, line)| Op::DoneLogged { week, slug, line }),
    ]
}

fn state_op() -> impl Strategy<Value = Op> {
    let status = prop_oneof![
        Just(RexompTabStatus::Active),
        Just(RexompTabStatus::Wrapping),
        Just(RexompTabStatus::Wrapped)
    ];
    let pane_state = prop_oneof![
        Just(PaneState::Running),
        Just(PaneState::Idle),
        Just(PaneState::Closing)
    ];
    prop_oneof![
        key().prop_map(|id| Op::ProjectCreated {
            project: project(&id)
        }),
        (key(), key(), 0..4u64).prop_map(|(id, block, at)| Op::MasterStarted {
            master: master(&id, &block, at)
        }),
        (key(), 0..4u64).prop_map(|(id, at)| Op::MasterActive { id, at }),
        key().prop_map(|id| Op::MasterEnded { id }),
        (key(), status).prop_map(|(slug, status)| Op::RexompTabSpawned {
            rexomp_tab: rexomp_tab(&slug, status)
        }),
        (key(), key()).prop_map(|(slug, block)| Op::RexompTabRexTab {
            slug,
            rex_session: "s".to_owned(),
            block,
            window: "w".to_owned(),
            tab: "t".to_owned(),
            model: None,
            effort: None,
        }),
        (key(), pane_state.clone()).prop_map(|(id, state)| Op::PaneOpened {
            pane: pane(&id, state)
        }),
        (key(), pane_state, proptest::option::of(0..3u64)).prop_map(|(pane_id, state, done_at)| {
            Op::PaneStateSet {
                pane_id,
                state,
                done_at,
            }
        }),
        key().prop_map(|pane_id| Op::PaneClosed { pane_id }),
        (key(), key()).prop_map(|(key, text)| note(&key, &text)),
        key().prop_map(|key| Op::DebugNoteRemoved { key }),
        side_agent_op(),
    ]
}

fn side_agent(id: &str, block: &str, session: Option<&str>) -> SideAgent {
    SideAgent {
        id: id.to_owned(),
        role: "trigger".to_owned(),
        block: block.to_owned(),
        pane: None,
        cwd: "/w".to_owned(),
        trigger: None,
        close_on_apply: false,
        agent: "omp".to_owned(),
        model: None,
        effort: None,
        defaults: None,
        session_file: session.map(str::to_owned),
        process: AgentProcess {
            pid: 1,
            started: None,
        },
    }
}

fn side_agent_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (key(), key(), proptest::option::of(key())).prop_map(|(id, block, session)| {
            Op::SideAgentStarted {
                agent: Box::new(side_agent(&id, &block, session.as_deref())),
            }
        }),
        (key(), key()).prop_map(|(block, file)| Op::SideAgentTranscript { block, file }),
        key().prop_map(|id| Op::SideAgentEnded { id }),
    ]
}

#[test]
fn a_side_agent_keeps_its_session_and_pane_until_it_ends() {
    let mut state = State::default();
    let mut at = 0;
    let mut apply = |state: &mut State, op: Op| {
        at += 1;
        Reducer::reduce(state, &intent(at, op), &KIT).unwrap()
    };
    let started = |agent: SideAgent| Op::SideAgentStarted {
        agent: Box::new(agent),
    };
    let transcript = |block: &str| Op::SideAgentTranscript {
        block: block.to_owned(),
        file: "/s".to_owned(),
    };
    let placed = SideAgent {
        pane: Some(pane("p", PaneState::Running)),
        ..side_agent("a", "b1", None)
    };
    apply(&mut state, started(placed));
    assert_eq!(apply(&mut state, transcript("other")), Effect::Unchanged);
    apply(&mut state, transcript("b1"));
    // Its own process is known only after its session may be.
    apply(&mut state, started(side_agent("a", "b1", None)));
    let kept = state.side_agent_in("b1").unwrap();
    assert_eq!(kept.session_file.as_deref(), Some("/s"));
    assert_eq!(kept.pane.as_ref().unwrap().pane_id, "p");
    apply(&mut state, Op::SideAgentEnded { id: "a".to_owned() });
    assert_eq!(state, State::default());
}

fn intents() -> impl Strategy<Value = Vec<Intent>> {
    proptest::collection::vec(op(), 0..24).prop_map(|ops| {
        ops.into_iter()
            .enumerate()
            .map(|(n, op)| intent(n as u64 + 1, op))
            .collect()
    })
}

fn doc_of(state: &State, doc: Doc) -> String {
    match doc {
        Doc::Project => format!("{:?}", state.project),
        Doc::Masters => format!("{:?}", state.masters),
        Doc::RexompTabs => format!("{:?}", state.rexomp_tabs),
        Doc::Panes => format!("{:?}", state.panes),
        Doc::DebugNotes => format!("{:?}", state.debug_notes),
        Doc::Memory => format!("{:?} {:?}", state.memory, state.done),
        Doc::Subs => format!("{:?}", state.subs),
        Doc::SideAgents => format!("{:?}", state.side_agents),
    }
}

proptest! {
    /// The overlay may fold an intent the core has just applied: applying twice equals once.
    #[test]
    fn every_op_is_idempotent(history in intents(), last in op()) {
        let mut state = State::default();
        Reducer::fold(&mut state, &history, &KIT);
        let last = intent(1_000, last);
        let _ = Reducer::reduce(&mut state, &last, &KIT);
        let once = state.clone();
        prop_assert_ne!(Reducer::reduce(&mut state, &last, &KIT), Ok(Effect::Changed));
        prop_assert_eq!(state, once);
    }

    /// Effects are honest and a rejection or an op never touches a file other than its own.
    #[test]
    fn effects_match_the_change_and_stay_in_the_ops_doc(history in intents(), last in op()) {
        let mut state = State::default();
        Reducer::fold(&mut state, &history, &KIT);
        let before = state.clone();
        let last = intent(1_000, last);
        let result = Reducer::reduce(&mut state, &last, &KIT);
        match result {
            Ok(Effect::Changed) => prop_assert_ne!(&state, &before),
            Ok(Effect::Unchanged) | Err(_) => prop_assert_eq!(&state, &before),
        }
        for doc in Doc::ALL.into_iter().filter(|doc| *doc != last.op.doc()) {
            prop_assert_eq!(doc_of(&state, doc), doc_of(&before, doc));
        }
        // The store writes only the memory files an op names.
        let named = last.op.memory_paths();
        let others = |state: &State| -> Vec<(String, String)> {
            state
                .memory
                .iter()
                .filter(|(path, _)| !named.contains(&path.as_str()))
                .map(|(path, content)| (path.clone(), content.clone()))
                .collect()
        };
        prop_assert_eq!(others(&state), others(&before));
    }

    #[test]
    fn intents_round_trip_through_json(history in intents()) {
        for intent in history {
            let text = serde_json::to_string(&intent).unwrap();
            prop_assert_eq!(serde_json::from_str::<Intent>(&text).unwrap(), intent);
        }
    }
}

#[test]
fn a_wrap_records_its_steps_and_keeps_its_committed_result() {
    let mut state = State::default();
    let slug = || "a".to_owned();
    let ops = [
        intent(
            1,
            Op::RexompTabSpawned {
                rexomp_tab: rexomp_tab("a", RexompTabStatus::Active),
            },
        ),
        intent(
            2,
            Op::WrapStarted {
                slug: slug(),
                result: WrapResult::Success,
                at: 2,
            },
        ),
        intent(
            3,
            Op::WrapCommitted {
                slug: slug(),
                result: WrapResult::Success,
                at: 3,
            },
        ),
        intent(
            4,
            Op::WrapStarted {
                slug: slug(),
                result: WrapResult::Error,
                at: 4,
            },
        ),
        intent(
            5,
            Op::WrapStepDone {
                slug: slug(),
                step: WrapStep::Branch,
            },
        ),
        intent(
            6,
            Op::WrapStepDone {
                slug: slug(),
                step: WrapStep::Branch,
            },
        ),
        intent(
            7,
            Op::RexompTabWrapped {
                slug: slug(),
                result: WrapResult::Success,
                at: 7,
            },
        ),
    ];
    Reducer::fold(&mut state, &ops, &KIT);
    let rexomp_tab = &state.rexomp_tabs[0];
    let wrap = rexomp_tab.wrap.as_ref().unwrap();
    assert_eq!(
        (wrap.result, wrap.started_at, wrap.committed_at),
        (WrapResult::Success, 2, Some(3))
    );
    assert_eq!(wrap.steps_done, [WrapStep::Branch]);
    assert_eq!(
        (rexomp_tab.status, rexomp_tab.wrapped_at, rexomp_tab.result),
        (RexompTabStatus::Wrapped, Some(7), Some(WrapResult::Success))
    );

    let early = intent(
        8,
        Op::WrapStepDone {
            slug: "b".to_owned(),
            step: WrapStep::Ping,
        },
    );
    assert!(Reducer::reduce(&mut state, &early, &KIT).is_err());
}

#[test]
fn pruning_forgets_tabs_wrapped_before_the_cutoff_with_their_wrapped_children() {
    let mut state = State::default();
    let wrapped = |slug: &str, at: Option<u64>| RexompTab {
        wrapped_at: at,
        ..*rexomp_tab(slug, RexompTabStatus::Wrapped)
    };
    state.rexomp_tabs = vec![
        wrapped("old", Some(10)),
        wrapped("recent", Some(20)),
        wrapped("undated", None),
        RexompTab {
            wrapped_at: Some(1),
            ..*rexomp_tab("wrapping", RexompTabStatus::Wrapping)
        },
        *rexomp_tab("active", RexompTabStatus::Active),
        RexompTab {
            parent: Some("old".to_owned()),
            ..wrapped("old-child", Some(30))
        },
        RexompTab {
            parent: Some("recent".to_owned()),
            ..wrapped("recent-child", Some(30))
        },
    ];
    let prune = intent(1, Op::RexompTabsPruned { wrapped_before: 20 });
    assert_eq!(
        Reducer::reduce(&mut state, &prune, &KIT),
        Ok(Effect::Changed)
    );
    let slugs: Vec<&str> = state.rexomp_tabs.iter().map(|t| t.slug.as_str()).collect();
    assert_eq!(
        slugs,
        ["recent", "undated", "wrapping", "active", "recent-child"]
    );
    assert_eq!(
        Reducer::reduce(&mut state, &prune, &KIT),
        Ok(Effect::Unchanged)
    );
}
