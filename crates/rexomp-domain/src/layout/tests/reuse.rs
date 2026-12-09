use super::*;

#[test]
fn a_done_ask_pane_is_never_handed_to_a_subagent_nor_the_reverse() {
    let mut world = World::new();
    world.open(PaneKind::Ask, None);
    world.done(0);
    world.tick(1_000);
    assert!(matches!(
        world.open(PaneKind::Agent, Some("a")),
        LayoutOp::Split { .. } | LayoutOp::NewSplit { .. }
    ));
    world.done(0);
    world.tick(1_000);
    assert!(matches!(
        world.open(PaneKind::Ask, None),
        LayoutOp::Split { .. }
    ));
}

#[test]
fn an_agent_reclaims_its_key_and_reuses_a_done_pane_for_12_s_only() {
    let mut world = World::new();
    world.open(PaneKind::Agent, Some("a"));
    assert_eq!(
        world.open(PaneKind::Agent, Some("a")),
        LayoutOp::Noop {
            pane: "p1".to_owned(),
        }
    );
    world.done(0);
    world.tick(11_999);
    assert_eq!(
        world.open(PaneKind::Agent, Some("b")),
        LayoutOp::Handoff {
            pane: "p1".to_owned(),
        }
    );
    world.done(0);
    world.tick(12_000);
    assert!(matches!(
        world.open(PaneKind::Agent, Some("c")),
        LayoutOp::Split { .. }
    ));
    // Services never reuse.
    world.done(1);
    assert!(matches!(
        world.open(PaneKind::Service, None),
        LayoutOp::Split { .. } | LayoutOp::NewSplit { .. }
    ));
}

#[test]
fn reuse_prefers_the_own_key_then_the_pane_done_first() {
    let mut world = World::new();
    world.open(PaneKind::Agent, Some("a"));
    world.open(PaneKind::Agent, Some("b"));
    world.open(PaneKind::Agent, Some("c"));
    world.done(2);
    world.tick(1_000);
    world.done(0);
    world.tick(1_000);
    world.done(0);
    // p3 done first, but b reclaims its own pane.
    assert_eq!(
        world.open(PaneKind::Agent, Some("b")),
        LayoutOp::Handoff {
            pane: "p2".to_owned(),
        }
    );
    assert_eq!(
        world.open(PaneKind::Agent, Some("z")),
        LayoutOp::Handoff {
            pane: "p3".to_owned(),
        }
    );
}

#[test]
fn rows_whose_block_closed_are_pruned_but_not_other_sessions() {
    let mut world = World::new();
    world.open(PaneKind::Service, None);
    let mut gone = row("gone", "block:closed", PaneKind::Agent);
    gone.anchor = ANCHOR.to_owned();
    let mut elsewhere = row("elsewhere", "block:other", PaneKind::Agent);
    elsewhere.anchor = "block:other-agent".to_owned();
    world.panes.extend([gone, elsewhere]);
    assert_eq!(Layout::prune(&world.sim.view(), &world.panes), ["gone"]);
}
