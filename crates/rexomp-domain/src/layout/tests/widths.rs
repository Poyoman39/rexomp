use super::*;

#[test]
fn opening_and_equalizing_never_resize_existing_columns_even_after_a_user_resize() {
    let mut world = World::with(TOP);
    world.band();
    world.open(PaneKind::Service, None);
    let band = world.panes[0].block.clone();
    let service = world.panes[1].block.clone();
    world
        .sim
        .apply(&LayoutOp::Resize {
            before: ANCHOR.to_owned(),
            after: service.clone(),
            dir: Dir::Horizontal,
            ratio: 0.6,
        })
        .unwrap();
    let widths = |world: &World| {
        [ANCHOR, service.as_str(), band.as_str()]
            .map(|block| world.rect(block))
            .map(|rect| (rect.x, rect.w))
    };
    let resized = widths(&world);
    world.equalize();
    world.open(PaneKind::Agent, None);
    world.open(PaneKind::Agent, None);
    assert!(
        widths(&world)
            .iter()
            .zip(&resized)
            .all(|(now, then)| (now.0 - then.0).abs() < EPS && (now.1 - then.1).abs() < EPS)
    );
    assert!((resized[0].1 - 0.39).abs() < EPS);
}

#[test]
fn a_new_column_gets_its_planned_width_back_but_an_older_one_keeps_the_users() {
    let mut world = World::new();
    world.open(PaneKind::Agent, None);
    let agent = world.panes[0].block.clone();
    world
        .sim
        .apply(&LayoutOp::Resize {
            before: ANCHOR.to_owned(),
            after: agent.clone(),
            dir: Dir::Horizontal,
            ratio: 0.7,
        })
        .unwrap();
    let request = req(PaneKind::Service, None);
    let ops = Layout::plan_open(
        &world.sim.view(),
        &world.panes,
        &request,
        world.now,
        world.fit,
    )
    .unwrap();
    let [placement, keep] = ops.as_slice() else {
        panic!("no keep in {ops:?}");
    };
    let service = world.sim.apply(placement).unwrap().unwrap();
    // The Rex app halves the new split after the call.
    world
        .sim
        .apply(&LayoutOp::Resize {
            before: ANCHOR.to_owned(),
            after: service.clone(),
            dir: Dir::Horizontal,
            ratio: 0.5,
        })
        .unwrap();
    let fix = Layout::plan_keep(&world.sim.view(), &service, keep).unwrap();
    assert!(matches!(
        &fix,
        LayoutOp::Resize { before, after, dir: Dir::Horizontal, ratio }
            if before == ANCHOR && *after == service && (ratio - 0.82).abs() < EPS
    ));
    world.sim.apply(&fix).unwrap();
    assert_eq!(Layout::plan_keep(&world.sim.view(), &service, keep), None);
    assert!((world.rect(&service).w - 0.18).abs() < EPS);
    assert!((world.rect(ANCHOR).w - 0.82 * 0.7).abs() < EPS);
    assert!((world.rect(&agent).w - 0.82 * 0.3).abs() < EPS);
}
