use proptest::prelude::*;

use super::{ClientInfo, ClientKind, Effect, Intent, Op, Reducer};
use crate::ids::OpId;
use crate::state::{Doc, Master, Pane, PaneKind, PaneState, Project, State, Worker, WorkerStatus};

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
        omp_session_file: None,
        started_at: 0,
        last_active_at: active,
        dashboard_block: None,
    }
}

fn worker(slug: &str, status: WorkerStatus) -> Box<Worker> {
    Box::new(Worker {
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
        prepared: false,
        links: Vec::new(),
        omp_session_file: None,
        created_at: 0,
        wrapped_at: None,
        result: None,
        spawned_by: None,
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
        Op::WorkerSpawned {
            worker: worker("a", WorkerStatus::Active),
        },
    );
    assert_eq!(Reducer::reduce(&mut state, &first), Ok(Effect::Changed));
    assert_eq!(state.workers[0].spawned_by, Some(first.id));
    assert_eq!(Reducer::reduce(&mut state, &first), Ok(Effect::Unchanged));

    let before = state.clone();
    let second = intent(2, first.op.clone());
    let rejection = Reducer::reduce(&mut state, &second).unwrap_err();
    assert!(rejection.reason.contains("already active"), "{rejection}");
    assert_eq!(state, before);
}

#[test]
fn a_wrapped_slug_can_be_spawned_again() {
    let mut state = State::default();
    let wrapped = Op::WorkerSpawned {
        worker: worker("a", WorkerStatus::Wrapped),
    };
    let again = Op::WorkerSpawned {
        worker: worker("a", WorkerStatus::Active),
    };
    Reducer::fold(&mut state, &[intent(1, wrapped), intent(2, again)]);
    assert_eq!(state.workers.len(), 1);
    assert_eq!(state.workers[0].status, WorkerStatus::Active);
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
    Reducer::fold(&mut state, &ops);
    assert_eq!(state.masters, vec![master("m1", "b", 0)]);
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
    Reducer::fold(&mut state, &ops);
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
    Reducer::fold(&mut state, &ops);
    assert_eq!(state.debug_notes.get("k").map(String::as_str), Some("v"));
}

#[test]
fn fold_applies_in_id_order_whatever_the_listing_order() {
    let mut state = State::default();
    Reducer::fold(
        &mut state,
        &[intent(2, note("k", "late")), intent(1, note("k", "early"))],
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

fn key() -> impl Strategy<Value = String> {
    prop_oneof![Just("a"), Just("b"), Just("c")].prop_map(str::to_owned)
}

fn op() -> impl Strategy<Value = Op> {
    let status = prop_oneof![
        Just(WorkerStatus::Active),
        Just(WorkerStatus::Wrapping),
        Just(WorkerStatus::Wrapped)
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
        (key(), status).prop_map(|(slug, status)| Op::WorkerSpawned {
            worker: worker(&slug, status)
        }),
        (key(), key()).prop_map(|(slug, block)| Op::WorkerTab {
            slug,
            rex_session: "s".to_owned(),
            block,
            window: "w".to_owned(),
            tab: "t".to_owned(),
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
    ]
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
        Doc::Workers => format!("{:?}", state.workers),
        Doc::Panes => format!("{:?}", state.panes),
        Doc::DebugNotes => format!("{:?}", state.debug_notes),
    }
}

proptest! {
    /// The overlay may fold an intent the core has just applied: applying twice equals once.
    #[test]
    fn every_op_is_idempotent(history in intents(), last in op()) {
        let mut state = State::default();
        Reducer::fold(&mut state, &history);
        let last = intent(1_000, last);
        let _ = Reducer::reduce(&mut state, &last);
        let once = state.clone();
        prop_assert_ne!(Reducer::reduce(&mut state, &last), Ok(Effect::Changed));
        prop_assert_eq!(state, once);
    }

    /// Effects are honest and a rejection or an op never touches a file other than its own.
    #[test]
    fn effects_match_the_change_and_stay_in_the_ops_doc(history in intents(), last in op()) {
        let mut state = State::default();
        Reducer::fold(&mut state, &history);
        let before = state.clone();
        let last = intent(1_000, last);
        let result = Reducer::reduce(&mut state, &last);
        match result {
            Ok(Effect::Changed) => prop_assert_ne!(&state, &before),
            Ok(Effect::Unchanged) | Err(_) => prop_assert_eq!(&state, &before),
        }
        for doc in Doc::ALL.into_iter().filter(|doc| *doc != last.op.doc()) {
            prop_assert_eq!(doc_of(&state, doc), doc_of(&before, doc));
        }
    }

    #[test]
    fn intents_round_trip_through_json(history in intents()) {
        for intent in history {
            let text = serde_json::to_string(&intent).unwrap();
            prop_assert_eq!(serde_json::from_str::<Intent>(&text).unwrap(), intent);
        }
    }
}
