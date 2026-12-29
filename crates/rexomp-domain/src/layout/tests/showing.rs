use super::*;
use crate::layout::PlanError;

/// The executor's `show`: place the block, take the replaced one away, then settle.
fn show(world: &mut World, block: &str) -> bool {
    let view = world.sim.view();
    let Some(showing) = Layout::plan_show(&view, &world.panes, ANCHOR, block, world.fit).unwrap()
    else {
        return false;
    };
    let (dir, place) = match showing.side {
        Side::Above => (Dir::Vertical, Place::Before),
        _ => (Dir::Vertical, Place::After),
    };
    world
        .sim
        .place(block, &showing.beside, dir, place, 0.5)
        .unwrap();
    let mut pane = row(block, block, PaneKind::Sub);
    pane.col = Some(showing.col);
    world.panes.push(pane);
    if let Some(old) = &showing.replaces {
        let old = world.panes.iter().position(|p| &p.pane_id == old).unwrap();
        let old = world.panes.remove(old);
        world.sim.close(&old.block).unwrap();
    } else {
        world.equalize();
    }
    for (block, keep) in &showing.keeps {
        if let Some(op) = Layout::plan_keep(&world.sim.view(), block, keep) {
            world.sim.apply(&op).unwrap();
        }
    }
    true
}

fn is_same(a: Rect, b: Rect) -> bool {
    [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h]
        .iter()
        .all(|d| d.abs() < EPS)
}

#[test]
fn an_agent_has_one_panel_until_it_is_closing() {
    let mut world = World::new();
    world.open(PaneKind::Panel, None);
    assert!(matches!(
        world.open(PaneKind::Panel, None),
        LayoutOp::Noop { .. }
    ));
    world.panes[0].state = PaneState::Closing;
    world.open(PaneKind::Panel, None);
    assert_eq!(world.panes.len(), 2);
}

#[test]
fn a_sub_shows_below_the_panel_and_the_next_one_takes_its_place() {
    let mut world = World::new();
    world.open(PaneKind::Panel, None);
    let panel = world.panes[0].block.clone();
    let resize = |world: &mut World, before: &str, after: &str, dir, ratio| {
        world.sim.resize(before, after, dir, ratio).unwrap();
    };
    resize(&mut world, ANCHOR, &panel, Dir::Horizontal, 0.7);
    assert!(show(&mut world, "block:one"));
    let (top, below) = (world.rect(&panel), world.rect("block:one"));
    assert!((top.w - 0.3).abs() < EPS && (top.h - 0.5).abs() < EPS);
    assert!((below.x - top.x).abs() < EPS && (below.y - 0.5).abs() < EPS);
    assert!((world.rect(ANCHOR).h - 1.0).abs() < EPS);

    resize(&mut world, &panel, "block:one", Dir::Vertical, 0.3);
    let (top, below) = (world.rect(&panel), world.rect("block:one"));
    assert!(show(&mut world, "block:two"));
    assert!(is_same(world.rect(&panel), top) && is_same(world.rect("block:two"), below));
    assert!(!world.sim.view().alive("block:one"));
    assert!(!show(&mut world, "block:two"), "it already shows");
}

#[test]
fn what_the_app_resizes_after_a_show_is_put_back() {
    let mut world = World::new();
    world.open(PaneKind::Panel, None);
    let panel = world.panes[0].block.clone();
    let view = world.sim.view();
    let showing = Layout::plan_show(&view, &world.panes, ANCHOR, "block:one", world.fit)
        .unwrap()
        .unwrap();
    show(&mut world, "block:one");
    let before = world.rect(&panel);
    world
        .sim
        .resize(ANCHOR, &panel, Dir::Horizontal, 0.5)
        .unwrap();
    let [(block, keep)] = showing.keeps.as_slice() else {
        panic!("only the column's width: {:?}", showing.keeps);
    };
    let op = Layout::plan_keep(&world.sim.view(), block, keep).unwrap();
    world.sim.apply(&op).unwrap();
    assert!(is_same(world.rect(&panel), before));
}

#[test]
fn hiding_or_closing_the_shown_sub_gives_the_column_back_to_the_panel() {
    let mut world = World::new();
    world.open(PaneKind::Panel, None);
    let panel = world.panes[0].block.clone();
    let alone = world.rect(&panel);
    show(&mut world, "block:one");
    // A block gone with its program is pruned from the rows as any pane.
    world.sim.close("block:one").unwrap();
    assert_eq!(
        Layout::prune(&world.sim.view(), &world.panes),
        ["block:one"]
    );
    world.panes.pop();
    world.equalize();
    assert!(is_same(world.rect(&panel), alone));
    world.check();
}

#[test]
fn a_native_view_and_a_sub_take_turns_below_the_panel() {
    let mut world = World::new();
    world.open(PaneKind::Panel, None);
    world.open(PaneKind::Agent, Some("native"));
    let view = world.rect(&world.panes[1].block);
    show(&mut world, "block:one");
    assert_eq!(world.panes.len(), 2);
    assert!(is_same(world.rect("block:one"), view));
}

#[test]
fn in_a_narrow_tab_the_panel_is_the_strip_and_the_sub_shares_the_rest_with_the_agent() {
    let mut world = World::with(TOP);
    world.open(PaneKind::Panel, None);
    let panel = world.panes[0].block.clone();
    let strip = world.rect(&panel);
    assert!((strip.w - 1.0).abs() < EPS && (strip.h - 2.0 * f64::from(STRIP) / 100.0).abs() < EPS);
    show(&mut world, "block:one");
    let sub = world.rect("block:one");
    let anchor = world.rect(ANCHOR);
    assert!(is_same(world.rect(&panel), strip));
    assert!((sub.w - 1.0).abs() < EPS && (sub.y - strip.h).abs() < EPS);
    assert!((sub.h - anchor.h).abs() < EPS && anchor.y > sub.y);
    show(&mut world, "block:two");
    assert!(is_same(world.rect(&panel), strip) && is_same(world.rect("block:two"), sub));
}

#[test]
fn without_a_panel_a_sub_shows_in_the_agents_own_column() {
    for (fit, is_above) in [(COLUMN, true), (TOP, false)] {
        let mut world = World::with(fit);
        world.open(PaneKind::Agent, None);
        let view = world.rect(&world.panes[0].block);
        show(&mut world, "block:one");
        let (sub, anchor) = (world.rect("block:one"), world.rect(ANCHOR));
        assert_eq!(sub.y < anchor.y, is_above);
        assert!((sub.w - anchor.w).abs() < EPS && (sub.h - anchor.h).abs() < EPS);
        assert!(is_same(world.rect(&world.panes[0].block), view));
    }
}

#[test]
fn a_caller_that_closed_shows_nothing() {
    let mut world = World::new();
    world.open(PaneKind::Panel, None);
    world.sim.close(ANCHOR).unwrap();
    assert_eq!(
        Layout::plan_show(
            &world.sim.view(),
            &world.panes,
            ANCHOR,
            "block:one",
            world.fit
        ),
        Err(PlanError::AnchorMissing(ANCHOR.to_owned()))
    );
}
