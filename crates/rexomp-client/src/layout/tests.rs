use rexomp_domain::layout::{Dir, Rect};
use rexomp_domain::ops::Op;
use rexomp_domain::ports::Rex;
use rexomp_domain::state::{PaneKind, PaneState};
use rexomp_memory::Kit;
use rexomp_store::overlay::Overlay;

use super::{How, LayoutExec, LayoutLock, Opened};
use crate::lifecycle::Ctx;
use crate::lifecycle::fakes::{MASTER, SESSION, Scratch};
use crate::pane::{PaneFiles, PaneSpec};

fn spec(kind: PaneKind, label: &str, key: Option<&str>) -> PaneSpec {
    PaneSpec {
        anchor: MASTER.to_owned(),
        kind,
        label: label.to_owned(),
        key: key.map(str::to_owned),
        rows: None,
        argv: vec!["sleep".to_owned(), "1".to_owned()],
        cwd: "/".into(),
    }
}

fn open(ctx: &Ctx<'_>, kind: PaneKind, label: &str, key: Option<&str>) -> Opened {
    LayoutExec::open(ctx, &spec(kind, label, key)).unwrap()
}

fn rect(scratch: &Scratch, block: &str) -> Rect {
    scratch
        .rex
        .view()
        .tree_of(MASTER)
        .unwrap()
        .rect(block)
        .unwrap()
}

#[test]
fn agents_stack_in_a_narrow_column_between_the_anchor_and_the_services() {
    let scratch = Scratch::new();
    let ctx = scratch.master();
    let agents: Vec<Opened> = (0..3)
        .map(|n| open(&ctx, PaneKind::Agent, &format!("Agent {n}"), None))
        .collect();
    let services: Vec<Opened> = (0..2)
        .map(|n| open(&ctx, PaneKind::Service, &format!("dev {n}"), None))
        .collect();
    assert!(agents.iter().all(|o| o.how == How::Opened));
    let anchor = rect(&scratch, MASTER);
    assert!((anchor.w - 0.82 * 0.82).abs() < 1e-9 && (anchor.h - 1.0).abs() < 1e-9);
    let l: Vec<Rect> = agents.iter().map(|o| rect(&scratch, &o.block)).collect();
    let r: Vec<Rect> = services.iter().map(|o| rect(&scratch, &o.block)).collect();
    assert!(l.iter().all(|rect| {
        (rect.h - 1.0 / 3.0).abs() < 1e-9
            && (rect.w - 0.82 * 0.18).abs() < 1e-9
            && (rect.x - 0.82 * 0.82).abs() < 1e-9
    }));
    assert!(r.iter().all(|rect| {
        (rect.h - 0.5).abs() < 1e-9
            && (rect.x - 0.82).abs() < 1e-9
            && (rect.x + rect.w - 1.0).abs() < 1e-9
    }));
    // Each pane starts as the host, its command waiting in its spec.
    let opened = scratch.rex.opened.lock().unwrap();
    assert!(
        opened[0]
            .argv
            .join(" ")
            .ends_with(&format!("_pane {}", agents[0].pane_id))
    );
    assert_eq!(opened[0].label, "Agent 0");
    assert_eq!(
        PaneFiles::take(&scratch.dir, &agents[0].pane_id)
            .unwrap()
            .argv,
        ["sleep", "1"]
    );
    let state = Overlay::read(&scratch.dir, &Kit).unwrap().state;
    assert_eq!(state.panes.len(), 5);
}

fn detached(ctx: &Ctx<'_>) -> String {
    ctx.rex
        .block_new_detached(SESSION, "/".as_ref(), &[], &[], "sub")
        .unwrap()
}

#[test]
fn showing_a_sub_swaps_the_shown_one_and_hiding_it_leaves_the_panel() {
    let scratch = Scratch::new();
    let ctx = scratch.master();
    let panel = open(&ctx, PaneKind::Panel, "Subagents", None);
    let alone = rect(&scratch, &panel.block);
    assert_eq!(
        open(&ctx, PaneKind::Panel, "Subagents", None).how,
        How::Running
    );
    let (one, two) = (detached(&ctx), detached(&ctx));
    let shown = || -> Vec<String> {
        let state = ctx.state().unwrap();
        let subs = state.panes.into_iter().filter(|p| p.kind == PaneKind::Sub);
        subs.map(|p| p.block).collect()
    };

    LayoutExec::show(&ctx, &one, MASTER).unwrap();
    let (top, below) = (rect(&scratch, &panel.block), rect(&scratch, &one));
    assert_eq!((top.x, top.w), (alone.x, alone.w));
    assert!((top.h - 0.5).abs() < 1e-9 && (below.y - 0.5).abs() < 1e-9);
    LayoutExec::show(&ctx, &two, MASTER).unwrap();
    assert_eq!(rect(&scratch, &panel.block), top);
    assert_eq!(rect(&scratch, &two), below);
    assert_eq!(shown(), [two.as_str()]);
    assert!(!scratch.rex.view().alive(&one) && scratch.rex.alive(&one));

    // A closed block takes no place.
    assert!(LayoutExec::show(&ctx, "block:gone", MASTER).is_err());
    assert_eq!(shown(), [two.as_str()]);

    LayoutExec::hide(&ctx, &two, MASTER).unwrap();
    LayoutExec::hide(&ctx, &two, MASTER).unwrap();
    assert_eq!(rect(&scratch, &panel.block), alone);
    assert!(shown().is_empty() && scratch.rex.alive(&two));
}

#[test]
fn a_shown_sub_moves_to_its_own_tab_once_and_back() {
    let scratch = Scratch::new();
    let ctx = scratch.master();
    let panel = open(&ctx, PaneKind::Panel, "Subagents", None);
    let alone = rect(&scratch, &panel.block);
    let sub = detached(&ctx);
    LayoutExec::show(&ctx, &sub, MASTER).unwrap();
    LayoutExec::open_tab(&ctx, &sub, MASTER).unwrap();
    assert_eq!(rect(&scratch, &panel.block), alone);
    let windows = scratch.rex.view().windows.len();
    LayoutExec::open_tab(&ctx, &sub, MASTER).unwrap();
    assert_eq!(scratch.rex.view().windows.len(), windows);
    LayoutExec::show(&ctx, &sub, MASTER).unwrap();
    assert!((rect(&scratch, &sub).h - 0.5).abs() < 1e-9);
}

#[test]
fn an_unshown_tab_counts_as_unknown_so_agents_open_in_the_column() {
    let scratch = Scratch::new();
    *scratch.rex.unshown.lock().unwrap() = true;
    let ctx = scratch.master();
    let agent = open(&ctx, PaneKind::Agent, "Agent", None);
    let anchor = rect(&scratch, MASTER);
    let view = rect(&scratch, &agent.block);
    assert!(anchor.y.abs() < 1e-9 && (anchor.h - 1.0).abs() < 1e-9);
    assert!((view.x - anchor.w).abs() < 1e-9 && (view.w - 0.18).abs() < 1e-9);
    assert!((view.h - 1.0).abs() < 1e-9);
}

#[test]
fn a_new_column_gets_its_width_back_from_the_app_but_a_user_resize_stays() {
    let scratch = Scratch::new();
    *scratch.rex.app_ratio.lock().unwrap() = Some(0.5);
    let ctx = scratch.master();
    let agent = open(&ctx, PaneKind::Agent, "Agent 0", None);
    assert!((rect(&scratch, &agent.block).w - 0.18).abs() < 1e-9);
    scratch
        .rex
        .resize_pane(SESSION, MASTER, &agent.block, Dir::Horizontal, 0.7)
        .unwrap();
    let second = open(&ctx, PaneKind::Agent, "Agent 1", None);
    open(&ctx, PaneKind::Service, "dev", None);
    assert!((rect(&scratch, MASTER).w - 0.82 * 0.7).abs() < 1e-9);
    assert!([&agent, &second].iter().all(|o| {
        let rect = rect(&scratch, &o.block);
        (rect.w - 0.82 * 0.3).abs() < 1e-9 && (rect.h - 0.5).abs() < 1e-9
    }));
}

#[test]
fn a_done_agent_pane_is_handed_over_and_its_key_reclaimed() {
    let scratch = Scratch::new();
    let ctx = scratch.master();
    let first = open(&ctx, PaneKind::Agent, "Explore", Some("s1"));
    assert_eq!(
        open(&ctx, PaneKind::Agent, "Explore", Some("s1")).how,
        How::Running
    );
    ctx.queue(Op::PaneStateSet {
        pane_id: first.pane_id.clone(),
        state: PaneState::Idle,
        done_at: Some(ctx.now()),
    })
    .unwrap();
    let reused = open(&ctx, PaneKind::Agent, "Review", Some("s2"));
    assert_eq!(
        (reused.how, reused.block.as_str()),
        (How::Reused, first.block.as_str())
    );
    assert_eq!(
        PaneFiles::take(&scratch.dir, &first.pane_id).unwrap().label,
        "Review"
    );
    let state = Overlay::read(&scratch.dir, &Kit).unwrap().state;
    let row = &state.panes[0];
    assert_eq!(
        (row.state, row.key.as_deref(), row.label.as_str()),
        (PaneState::Running, Some("s2"), "Review")
    );
    assert!(
        scratch
            .rex
            .renamed
            .lock()
            .unwrap()
            .contains(&(first.block.clone(), "Review".to_owned()))
    );
}

#[test]
fn opening_a_pane_for_a_done_key_clears_its_mark() {
    let scratch = Scratch::new();
    let ctx = scratch.master();
    PaneFiles::mark_done(&scratch.dir, "s1").unwrap();
    open(&ctx, PaneKind::Agent, "Explore", Some("s1"));
    assert!(!PaneFiles::done(&scratch.dir, "s1"));
}

#[test]
fn a_closed_block_is_pruned_and_the_column_equalized() {
    let scratch = Scratch::new();
    let ctx = scratch.master();
    let a = open(&ctx, PaneKind::Service, "a", None);
    let b = open(&ctx, PaneKind::Service, "b", None);
    let c = open(&ctx, PaneKind::Service, "c", None);
    scratch.rex.block_close(&b.block).unwrap();
    LayoutExec::equalize(&ctx, MASTER).unwrap();
    assert!((rect(&scratch, &a.block).h - 0.5).abs() < 1e-9);
    assert!((rect(&scratch, &c.block).h - 0.5).abs() < 1e-9);
    let state = Overlay::read(&scratch.dir, &Kit).unwrap().state;
    assert!(state.panes.iter().all(|p| p.pane_id != b.pane_id));
    assert!(LayoutLock::acquire(&scratch.dir, SESSION)._file.is_some());
}

#[test]
fn with_services_first_the_agent_column_opens_right_of_the_anchor() {
    let scratch = Scratch::new();
    let ctx = scratch.master();
    let service = open(&ctx, PaneKind::Service, "dev", None);
    let agents: Vec<Opened> = (0..2)
        .map(|n| open(&ctx, PaneKind::Agent, &format!("Agent {n}"), None))
        .collect();
    let anchor = rect(&scratch, MASTER);
    assert!((anchor.w - 0.82 * 0.78).abs() < 1e-9);
    let dev = rect(&scratch, &service.block);
    assert!(
        (dev.x - 0.82).abs() < 1e-9 && (dev.w - 0.18).abs() < 1e-9 && (dev.h - 1.0).abs() < 1e-9
    );
    assert!(agents.iter().map(|o| rect(&scratch, &o.block)).all(|rect| {
        (rect.x - anchor.w).abs() < 1e-9
            && (rect.w - 0.82 * 0.22).abs() < 1e-9
            && (rect.h - 0.5).abs() < 1e-9
    }));
}

#[test]
fn closing_an_agent_keeps_the_column_for_the_others() {
    let scratch = Scratch::new();
    let ctx = scratch.master();
    let agents: Vec<Opened> = (0..3)
        .map(|n| open(&ctx, PaneKind::Agent, &format!("Agent {n}"), None))
        .collect();
    scratch.rex.block_close(&agents[1].block).unwrap();
    LayoutExec::equalize(&ctx, MASTER).unwrap();
    let anchor = rect(&scratch, MASTER);
    assert!((anchor.w - 0.82).abs() < 1e-9 && (anchor.h - 1.0).abs() < 1e-9);
    assert!([&agents[0], &agents[2]].iter().all(|o| {
        let rect = rect(&scratch, &o.block);
        (rect.x - 0.82).abs() < 1e-9 && (rect.w - 0.18).abs() < 1e-9 && (rect.h - 0.5).abs() < 1e-9
    }));
}
