use super::*;

#[test]
fn the_first_agent_opens_a_narrow_column_right_of_the_anchor() {
    let mut world = World::new();
    assert_eq!(
        world.open(PaneKind::Agent, None),
        LayoutOp::Split {
            target: ANCHOR.to_owned(),
            side: Side::Right,
            ratio: PERCENT,
        }
    );
    world.check();
    let agent = world.rect(&world.panes[0].block);
    assert!((agent.x - 0.82).abs() < EPS && (agent.w - 0.18).abs() < EPS);
    assert!((world.rect(ANCHOR).w - 0.82).abs() < EPS);
    assert!((agent.h - 1.0).abs() < EPS);
}

#[test]
fn next_agents_stack_in_the_agent_column() {
    let mut world = World::new();
    world.open(PaneKind::Agent, None);
    (1..4).for_each(|n| {
        let last = world.panes[n - 1].block.clone();
        assert_eq!(
            world.open(PaneKind::Agent, None),
            LayoutOp::Split {
                target: last,
                side: Side::Below,
                ratio: 50,
            }
        );
        world.check();
    });
    assert!(
        world
            .column(Column::L)
            .iter()
            .all(|rect| (rect.w - 0.18).abs() < EPS && (rect.h - 0.25).abs() < EPS)
    );
}

#[test]
fn closing_an_agent_keeps_the_column_for_the_others() {
    let mut world = World::new();
    world.band();
    (0..3).for_each(|_| {
        world.open(PaneKind::Agent, None);
    });
    world.close("p2");
    world.check();
    assert!(
        world
            .column(Column::L)
            .iter()
            .all(|rect| (rect.x - 0.468).abs() < EPS
                && (rect.w - 0.182).abs() < EPS
                && (rect.h - 0.5).abs() < EPS)
    );
    world.close("p1");
    world.close("p3");
    world.check();
    assert!((world.rect(ANCHOR).w - 0.65).abs() < EPS);
}

#[test]
fn children_stack_below_the_band_which_counts_as_one_pane() {
    let mut world = World::new();
    world.band();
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
    world.open(PaneKind::Init, None);
    world.check();
    assert!((world.rect(&world.panes[0].block).h - 1.0 / 3.0).abs() < EPS);
}

#[test]
fn odd_counts_split_by_leaves_so_rounding_favors_the_first_pane() {
    let mut world = World::new();
    for _ in 0..3 {
        world.open(PaneKind::Agent, None);
    }
    world.check();
    let ops = Layout::plan_equalize(&world.sim.view(), &world.panes, ANCHOR, world.fit);
    assert!(ops.is_empty());
    for rect in world.column(Column::L) {
        assert!((rect.h - 1.0 / 3.0).abs() < EPS);
    }
}

#[test]
fn a_kind_goes_below_the_last_pane_of_its_column() {
    let mut world = World::new();
    world.open(PaneKind::Service, None);
    world.open(PaneKind::Init, None);
    let last = world.panes[0].block.clone();
    assert_eq!(
        world.open(PaneKind::Service, None),
        LayoutOp::Split {
            target: last,
            side: Side::Below,
            ratio: 50,
        }
    );
    world.check();
    assert!(
        world
            .column(Column::Command)
            .iter()
            .all(|rect| (rect.h - 0.5).abs() < EPS)
    );
}

#[test]
fn with_a_band_or_r_panes_the_agent_column_opens_right_of_the_anchor() {
    let mut world = World::new();
    assert_eq!(
        world.open(PaneKind::Service, None),
        LayoutOp::Split {
            target: ANCHOR.to_owned(),
            side: Side::Right,
            ratio: PERCENT,
        }
    );
    world.open(PaneKind::Init, None);
    world.band();
    assert_eq!(
        world.open(PaneKind::Agent, None),
        LayoutOp::Split {
            target: ANCHOR.to_owned(),
            side: Side::Right,
            ratio: 27,
        }
    );
    world.check();
    let left = 0.82 * 0.82;
    let anchor = world.rect(ANCHOR);
    let agent = world.rect(&world.panes[3].block);
    assert!((anchor.w + agent.w - left).abs() < EPS && (agent.w - 0.18).abs() < 0.01);
    let service = world.rect(&world.panes[0].block);
    assert!((service.x - left).abs() < EPS && (service.w - 0.82 * 0.18).abs() < EPS);
}

#[test]
fn a_command_pane_opened_after_agents_goes_right_of_the_agent_column() {
    let mut world = World::new();
    world.open(PaneKind::Agent, None);
    world.open(PaneKind::Agent, None);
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
    let service = world.rect(&world.panes[2].block);
    assert!((service.x - 0.82).abs() < EPS && (service.w - 0.18).abs() < EPS);
    assert!((service.h - 1.0).abs() < EPS);
}

#[test]
fn with_a_band_services_open_a_command_column_before_it_and_stack_in_it() {
    let mut world = World::new();
    world.band();
    world.open(PaneKind::Agent, None);
    let LayoutOp::NewSplit {
        dir, side, ratio, ..
    } = world.open(PaneKind::Service, None)
    else {
        panic!("expected a new split");
    };
    assert_eq!(
        (dir, side, ratio),
        (Dir::Horizontal, Place::After, Some(1.0 - 0.18 / 0.65))
    );
    assert_eq!(world.panes[2].col, Some(Column::Command));
    let first = world.panes[2].block.clone();
    assert_eq!(
        world.open(PaneKind::Service, None),
        LayoutOp::Split {
            target: first,
            side: Side::Below,
            ratio: 50,
        }
    );
    world.check();
    assert!(
        world
            .column(Column::Command)
            .iter()
            .zip([0.0, 0.5])
            .all(|(rect, y)| {
                (rect.x - 0.47).abs() < EPS
                    && (rect.w - 0.18).abs() < EPS
                    && (rect.y - y).abs() < EPS
                    && (rect.h - 0.5).abs() < EPS
            })
    );
    let band = world.rect(&world.panes[0].block);
    assert!((band.x - 0.65).abs() < EPS && (band.h - 1.0).abs() < EPS);
}

#[test]
fn the_command_column_opens_narrow_before_the_band_and_keeps_its_width_on_close() {
    let mut world = World::new();
    world.band();
    world.open(PaneKind::Service, None);
    world.check();
    let band = world.panes[0].block.clone();
    let command = world.panes[1].block.clone();
    let spans = |world: &World, blocks: &[&str], edges: &[f64]| {
        blocks.iter().zip(edges.windows(2)).all(|(block, edge)| {
            let rect = world.rect(block);
            (rect.x - edge[0]).abs() < EPS && (rect.x + rect.w - edge[1]).abs() < EPS
        })
    };
    assert!(spans(
        &world,
        &[ANCHOR, &command, &band],
        &[0.0, 0.468, 0.65, 1.0]
    ));
    world.close("band");
    world.check();
    assert!(spans(&world, &[ANCHOR, &command], &[0.0, 0.72, 1.0]));
}

#[test]
fn onboarding_alone_opens_the_narrow_column_next_to_the_agent() {
    let mut world = World::new();
    assert_eq!(
        world.open(PaneKind::Onboarding, None),
        LayoutOp::Split {
            target: ANCHOR.to_owned(),
            side: Side::Right,
            ratio: PERCENT,
        }
    );
    world.check();
    let onboarding = world.rect(&world.panes[0].block);
    assert!((onboarding.x - 0.82).abs() < EPS && (onboarding.w - 0.18).abs() < EPS);
}

#[test]
fn onboarding_and_subagents_share_the_column_and_init_stays_under_the_band() {
    let mut world = World::new();
    world.band();
    world.open(PaneKind::Agent, None);
    world.open(PaneKind::Onboarding, None);
    world.open(PaneKind::Agent, None);
    world.open(PaneKind::Service, None);
    world.open(PaneKind::Init, None);
    world.check();
    let narrowed = 0.47 / 0.65;
    let l = world.column(Column::L);
    assert_eq!(l.len(), 3);
    assert!(l.iter().all(|rect| (rect.x - 0.468 * narrowed).abs() < EPS
        && (rect.w - 0.182 * narrowed).abs() < EPS
        && (rect.h - 1.0 / 3.0).abs() < 0.01));
    let command = world.column(Column::Command);
    assert_eq!(command.len(), 1);
    assert!((command[0].x - 0.47).abs() < EPS && (command[0].w - 0.18).abs() < EPS);
    let r = world.column(Column::R);
    assert_eq!(r.len(), 1);
    assert!((r[0].x - 0.65).abs() < EPS);
}

#[test]
fn the_band_goes_above_one_r_pane_or_around_several() {
    let mut world = World::new();
    world.open(PaneKind::Agent, None);
    let ops = Layout::plan_band(&world.sim.view(), &world.panes, ANCHOR, Some("band")).unwrap();
    assert!(matches!(
        ops.as_slice(),
        [LayoutOp::NewSplit {
            dir: Dir::Horizontal,
            side: Place::After,
            ratio: Some(ratio),
            ..
        }, LayoutOp::Keep {
            dir: Dir::Horizontal,
            side: Place::After,
            ratio: kept,
        }] if (ratio - 0.65).abs() < EPS && kept == ratio
    ));
    world.open(PaneKind::Init, None);
    let child = world.panes[1].block.clone();
    assert_eq!(
        Layout::plan_band(&world.sim.view(), &world.panes, ANCHOR, Some("band")).unwrap(),
        [LayoutOp::Split {
            target: child,
            side: Side::Above,
            ratio: 50,
        }]
    );
    world.open(PaneKind::Init, None);
    let ops = Layout::plan_band(&world.sim.view(), &world.panes, ANCHOR, Some("band")).unwrap();
    assert!(matches!(
        ops.as_slice(),
        [LayoutOp::NewSplit {
            dir: Dir::Vertical,
            side: Place::Before,
            ratio: None,
            ..
        }]
    ));
    world.band();
    world.check();
    assert!(
        Layout::plan_band(&world.sim.view(), &world.panes, ANCHOR, Some("band"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_band_alone_takes_the_whole_right_column() {
    let mut world = World::new();
    world.band();
    world.check();
    let band = world.rect(&world.panes[0].block);
    assert!((band.h - 1.0).abs() < EPS && (band.w - 0.35).abs() < EPS);
}

#[test]
fn a_band_stack_keeps_its_fixed_rows_reclaims_keys_and_the_others_share_the_rest() {
    let mut world = World::with(Fit {
        tab_rows: Some(60),
        ..COLUMN
    });
    world.stack("overview", Some(8));
    world.stack("issues", None);
    let issues = world.panes[1].block.clone();
    assert_eq!(
        Layout::plan_band(&world.sim.view(), &world.panes, ANCHOR, Some("worktrees")).unwrap(),
        [LayoutOp::Split {
            target: issues,
            side: Side::Below,
            ratio: 50,
        }]
    );
    world.stack("worktrees", None);
    world.stack("issues", None);
    assert_eq!(world.panes.len(), 3);
    world.open(PaneKind::Init, None);
    world.check();
    let overview = 12.0 / 60.0;
    let share = (1.0 - overview) / 3.0;
    let rects: Vec<Rect> = world.panes.iter().map(|p| world.rect(&p.block)).collect();
    assert!((rects[0].y).abs() < EPS && (rects[0].h - overview).abs() < EPS);
    assert!(rects[1..].iter().all(|rect| (rect.h - share).abs() < EPS));
    assert!(rects.windows(2).all(|pair| pair[0].y < pair[1].y));
}
