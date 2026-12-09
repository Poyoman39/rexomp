use super::*;

#[test]
fn in_column_mode_ask_panes_stack_above_the_anchor_sharing_half_its_height() {
    let mut world = World::new();
    world.band();
    world.open(PaneKind::Agent, None);
    assert_eq!(
        world.open(PaneKind::Ask, None),
        LayoutOp::Split {
            target: ANCHOR.to_owned(),
            side: Side::Above,
            ratio: 50,
        }
    );
    assert_eq!(world.panes[2].col, Some(Column::Stack));
    world.check();
    let first = world.panes[2].block.clone();
    assert_eq!(
        world.open(PaneKind::Ask, None),
        LayoutOp::Split {
            target: first,
            side: Side::Below,
            ratio: 50,
        }
    );
    world.check();
    assert!([2, 3].iter().zip([0.0, 0.25]).all(|(index, y)| {
        let ask = world.rect(&world.panes[*index].block);
        (ask.y - y).abs() < EPS
            && (ask.h - 0.25).abs() < EPS
            && ask.x.abs() < EPS
            && (ask.w - 0.468).abs() < EPS
    }));
    let anchor = world.rect(ANCHOR);
    assert!((anchor.y - 0.5).abs() < EPS && (anchor.h - 0.5).abs() < EPS);
    let agent = world.rect(&world.panes[1].block);
    assert!((agent.x - 0.468).abs() < EPS && (agent.w - 0.182).abs() < EPS);
    assert!(agent.y.abs() < EPS && (agent.h - 1.0).abs() < EPS);
    assert_eq!(
        Layout::arrangement(&world.sim.view(), &world.panes, ANCHOR, Arrangement::Top),
        Arrangement::Column
    );
    let agent = world.panes[1].block.clone();
    assert_eq!(
        world.open(PaneKind::Agent, None),
        LayoutOp::Split {
            target: agent,
            side: Side::Below,
            ratio: 50,
        }
    );
    let band = world.panes[0].block.clone();
    assert_eq!(
        world.open(PaneKind::Init, None),
        LayoutOp::Split {
            target: band,
            side: Side::Below,
            ratio: 50,
        }
    );
    world.check();
}

#[test]
fn in_column_mode_later_panes_open_beside_the_whole_anchor_column() {
    let mut world = World::new();
    world.open(PaneKind::Ask, None);
    world.fit = TOP;
    let LayoutOp::NewSplit {
        dir, side, ratio, ..
    } = world.open(PaneKind::Agent, None)
    else {
        panic!("expected a new split");
    };
    assert_eq!(
        (dir, side, ratio),
        (Dir::Horizontal, Place::After, Some(1.0 - 0.18))
    );
    assert_eq!(world.panes[1].col, Some(Column::L));
    world.check();
    let LayoutOp::NewSplit {
        dir, side, ratio, ..
    } = world.open(PaneKind::Service, None)
    else {
        panic!("expected a new split");
    };
    assert_eq!(
        (dir, side, ratio),
        (Dir::Horizontal, Place::After, Some(1.0 - 0.18))
    );
    world.check();
    world.band();
    world.check();
    world.open(PaneKind::Ask, None);
    world.check();
    let agent = world.rect(&world.panes[1].block);
    assert!((agent.x - 0.82 * 0.82 * 0.65).abs() < EPS);
    assert!((agent.w - 0.18 * 0.82 * 0.65).abs() < EPS);
    assert!((agent.h - 1.0).abs() < EPS);
}

#[test]
fn the_agent_column_widens_to_30_columns_up_to_half_the_tab() {
    assert_eq!(Layout::fit_agent_column_percent(18, Some(240)), 18);
    assert_eq!(Layout::fit_agent_column_percent(18, Some(120)), 25);
    assert_eq!(Layout::fit_agent_column_percent(18, Some(119)), 26);
    assert_eq!(Layout::fit_agent_column_percent(18, Some(40)), 50);
    assert_eq!(Layout::fit_agent_column_percent(18, Some(0)), 18);
    assert_eq!(Layout::fit_agent_column_percent(18, None), 18);
    assert_eq!(Layout::fit_agent_column_percent(40, Some(120)), 40);
}

#[test]
fn auto_puts_subagents_above_the_anchor_in_tabs_under_240_columns() {
    let auto = |columns| Layout::fit_arrangement(SubagentLayout::Auto, columns);
    assert_eq!(auto(Some(239)), Arrangement::Top);
    assert_eq!(auto(Some(240)), Arrangement::Column);
    assert_eq!(auto(None), Arrangement::Column);
    assert_eq!(
        Layout::fit_arrangement(SubagentLayout::Column, Some(80)),
        Arrangement::Column
    );
    assert_eq!(
        Layout::fit_arrangement(SubagentLayout::Top, Some(240)),
        Arrangement::Top
    );
}

#[test]
fn the_strip_is_6_rows_high_up_to_half_the_tab() {
    assert_eq!(Layout::fit_strip_percent(Some(60)), STRIP);
    assert_eq!(Layout::fit_strip_percent(Some(24)), 25);
    assert_eq!(Layout::fit_strip_percent(Some(10)), 50);
    assert_eq!(Layout::fit_strip_percent(None), 25);
}

#[test]
fn in_top_mode_agents_share_a_strip_above_the_anchor() {
    let mut world = World::with(TOP);
    world.band();
    assert_eq!(
        world.open(PaneKind::Agent, None),
        LayoutOp::Split {
            target: ANCHOR.to_owned(),
            side: Side::Above,
            ratio: STRIP,
        }
    );
    let first = world.panes[1].block.clone();
    assert_eq!(
        world.open(PaneKind::Agent, None),
        LayoutOp::Split {
            target: first,
            side: Side::Right,
            ratio: 50,
        }
    );
    let second = world.panes[2].block.clone();
    assert_eq!(
        world.open(PaneKind::Agent, None),
        LayoutOp::Split {
            target: second,
            side: Side::Right,
            ratio: 50,
        }
    );
    let strip = world.column(Column::L);
    assert_eq!(strip.len(), 3);
    assert!(
        strip
            .iter()
            .zip([0.0, 0.65 / 3.0, 1.3 / 3.0])
            .all(|(rect, x)| {
                (rect.x - x).abs() < EPS
                    && (rect.w - 0.65 / 3.0).abs() < EPS
                    && rect.y.abs() < EPS
                    && (rect.h - 0.1).abs() < EPS
            })
    );
    let anchor = world.rect(ANCHOR);
    assert!((anchor.y - 0.1).abs() < EPS && (anchor.h - 0.9).abs() < EPS);
    assert!(anchor.x.abs() < EPS && (anchor.w - 0.65).abs() < EPS);
    let band = world.rect(&world.panes[0].block);
    assert!((band.x - 0.65).abs() < EPS && (band.h - 1.0).abs() < EPS);
}

#[test]
fn in_top_mode_onboarding_goes_below_the_band() {
    let mut world = World::with(TOP);
    world.band();
    world.open(PaneKind::Agent, None);
    let band = world.panes[0].block.clone();
    assert_eq!(
        world.open(PaneKind::Onboarding, None),
        LayoutOp::Split {
            target: band,
            side: Side::Below,
            ratio: 50,
        }
    );
    assert_eq!(world.panes[2].col, Some(Column::R));
    let onboarding = world.rect(&world.panes[2].block);
    assert!((onboarding.x - 0.65).abs() < EPS && (onboarding.y - 0.5).abs() < EPS);
}

#[test]
fn in_top_mode_ask_panes_stack_below_the_anchor_sharing_half_its_height() {
    let mut world = World::with(TOP);
    world.band();
    world.open(PaneKind::Agent, None);
    assert_eq!(
        world.open(PaneKind::Ask, None),
        LayoutOp::Split {
            target: ANCHOR.to_owned(),
            side: Side::Below,
            ratio: 50,
        }
    );
    assert_eq!(world.panes[2].col, Some(Column::Stack));
    let first = world.panes[2].block.clone();
    assert_eq!(
        world.open(PaneKind::Ask, None),
        LayoutOp::Split {
            target: first,
            side: Side::Below,
            ratio: 50,
        }
    );
    let strip = world.rect(&world.panes[1].block);
    assert!(strip.x.abs() < EPS && (strip.w - 0.65).abs() < EPS);
    assert!(strip.y.abs() < EPS && (strip.h - 0.1).abs() < EPS);
    let anchor = world.rect(ANCHOR);
    assert!((anchor.y - 0.1).abs() < EPS && (anchor.h - 0.45).abs() < EPS);
    assert!([2, 3].iter().zip([0.55, 0.775]).all(|(index, y)| {
        let ask = world.rect(&world.panes[*index].block);
        (ask.y - y).abs() < EPS
            && (ask.h - 0.225).abs() < EPS
            && ask.x.abs() < EPS
            && (ask.w - 0.65).abs() < EPS
    }));
    let band = world.rect(&world.panes[0].block);
    assert!((band.x - 0.65).abs() < EPS && (band.h - 1.0).abs() < EPS);
    assert_eq!(
        Layout::arrangement(&world.sim.view(), &world.panes, ANCHOR, Arrangement::Column),
        Arrangement::Top
    );
    let strip = world.panes[1].block.clone();
    assert_eq!(
        world.open(PaneKind::Agent, None),
        LayoutOp::Split {
            target: strip,
            side: Side::Right,
            ratio: 50,
        }
    );
}

#[test]
fn in_top_mode_the_strip_and_the_right_area_span_the_anchor_and_its_stack() {
    let mut world = World::with(TOP);
    world.open(PaneKind::Ask, None);
    world.fit = COLUMN;
    let LayoutOp::NewSplit {
        dir, side, ratio, ..
    } = world.open(PaneKind::Agent, None)
    else {
        panic!("expected a new split");
    };
    assert_eq!(
        (dir, side, ratio),
        (Dir::Vertical, Place::Before, Some(0.1))
    );
    assert_eq!(world.panes[1].col, Some(Column::L));
    world.band();
    world.open(PaneKind::Init, None);
    let strip = world.rect(&world.panes[1].block);
    assert!(strip.y.abs() < EPS && (strip.h - 0.1).abs() < EPS && (strip.w - 0.65).abs() < EPS);
    let anchor = world.rect(ANCHOR);
    assert!((anchor.y - 0.1).abs() < EPS && (anchor.h - 0.45).abs() < EPS);
    let ask = world.rect(&world.panes[0].block);
    assert!((ask.y - 0.55).abs() < EPS && (ask.h - 0.45).abs() < EPS && (ask.w - 0.65).abs() < EPS);
    let band = world.rect(&world.panes[2].block);
    assert!((band.x - 0.65).abs() < EPS && band.y.abs() < EPS && (band.h - 0.5).abs() < EPS);
    let init = world.rect(&world.panes[3].block);
    assert!((init.x - 0.65).abs() < EPS && (init.y - 0.5).abs() < EPS);
    world.open(PaneKind::Service, None);
    let strip = world.rect(&world.panes[1].block);
    assert!(strip.y.abs() < EPS && (strip.w - 0.47).abs() < EPS);
    let command = world.rect(&world.panes[4].block);
    assert!((command.x - 0.47).abs() < EPS && (command.w - 0.18).abs() < EPS);
    assert!(command.y.abs() < EPS && (command.h - 1.0).abs() < EPS);
    let band = world.rect(&world.panes[2].block);
    assert!((band.x - 0.65).abs() < EPS && (band.w - 0.35).abs() < EPS);
}

#[test]
fn existing_subagent_panes_keep_their_layout_whatever_the_fit() {
    let mut world = World::new();
    world.open(PaneKind::Agent, None);
    world.fit = TOP;
    let first = world.panes[0].block.clone();
    assert_eq!(
        world.open(PaneKind::Agent, None),
        LayoutOp::Split {
            target: first,
            side: Side::Below,
            ratio: 50,
        }
    );
    world.check();

    let mut world = World::with(TOP);
    world.open(PaneKind::Agent, None);
    world.fit = COLUMN;
    let first = world.panes[0].block.clone();
    assert_eq!(
        world.open(PaneKind::Agent, None),
        LayoutOp::Split {
            target: first,
            side: Side::Right,
            ratio: 50,
        }
    );
}
