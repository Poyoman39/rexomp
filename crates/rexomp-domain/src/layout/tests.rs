use proptest::prelude::*;

use super::sim::Sim;
use super::{Dir, Layout, LayoutOp, OpenReq, Place, Rect};
use crate::ports::Side;
use crate::state::{Column, Pane, PaneKind, PaneState};

const ANCHOR: &str = "block:agent";
const EPS: f64 = 1e-6;

fn row(pane_id: &str, block: &str, kind: PaneKind) -> Pane {
    Pane {
        pane_id: pane_id.to_owned(),
        block: block.to_owned(),
        anchor: ANCHOR.to_owned(),
        col: Layout::column(kind),
        kind,
        label: format!("label of {pane_id}"),
        key: None,
        state: PaneState::Running,
        done_at: None,
        host_pid: None,
        runner_pid: None,
        child_pgid: None,
        owner_pid: None,
        created_at: 0,
    }
}

fn req(kind: PaneKind, key: Option<&str>) -> OpenReq {
    OpenReq {
        anchor: ANCHOR.to_owned(),
        kind,
        key: key.map(str::to_owned),
    }
}

/// The executor's loop on a simulated Rex window: plan, apply, equalize against the new view.
struct World {
    sim: Sim,
    panes: Vec<Pane>,
    now: u64,
    next: u32,
}

impl World {
    fn new() -> World {
        World {
            sim: Sim::new("session:s", "window:w", ANCHOR),
            panes: Vec::new(),
            now: 1_000_000,
            next: 0,
        }
    }

    fn open(&mut self, kind: PaneKind, key: Option<&str>) -> LayoutOp {
        let view = self.sim.view();
        let request = req(kind, key);
        let ops = Layout::plan_open(&view, &self.panes, &request, self.now).unwrap();
        // P3: the plan never depends on labels.
        let mut relabelled = self.panes.clone();
        for pane in &mut relabelled {
            pane.label = format!("Agent {} service init ask band", pane.pane_id.len());
        }
        assert_eq!(
            Layout::plan_open(&view, &relabelled, &request, self.now).unwrap(),
            ops
        );
        assert_eq!(ops.len(), 1);
        let op = ops[0].clone();
        match &op {
            LayoutOp::Noop { pane } => {
                let own = self.panes.iter().find(|p| &p.pane_id == pane).unwrap();
                assert_eq!(own.state, PaneState::Running);
                assert_eq!(own.key.as_deref(), key);
            }
            LayoutOp::Handoff { pane } => {
                let reused = self.panes.iter_mut().find(|p| &p.pane_id == pane).unwrap();
                assert_eq!((reused.kind, kind), (PaneKind::Agent, PaneKind::Agent));
                let done = reused.done_at.unwrap();
                assert!(self.now - done < Layout::REUSE_MS, "reuse after 12 s");
                reused.state = PaneState::Running;
                reused.done_at = None;
                reused.key = key.map(str::to_owned);
            }
            placement => {
                let block = self.sim.apply(placement).unwrap().unwrap();
                self.next += 1;
                let mut pane = row(&format!("p{}", self.next), &block, kind);
                pane.key = key.map(str::to_owned);
                pane.created_at = self.now;
                self.panes.push(pane);
                self.equalize();
            }
        }
        op
    }

    fn band(&mut self) {
        let ops = Layout::plan_band(&self.sim.view(), &self.panes, ANCHOR).unwrap();
        if let Some(op) = ops.first() {
            let block = self.sim.apply(op).unwrap().unwrap();
            self.panes.push(row("band", &block, PaneKind::Band));
            self.equalize();
        }
    }

    fn equalize(&mut self) {
        for op in Layout::plan_equalize(&self.sim.view(), &self.panes, ANCHOR) {
            self.sim.apply(&op).unwrap();
        }
        assert_eq!(
            Layout::plan_equalize(&self.sim.view(), &self.panes, ANCHOR),
            Vec::new(),
            "equalize is idempotent"
        );
    }

    fn done(&mut self, index: usize) {
        let now = self.now;
        if let Some(pane) = self
            .panes
            .iter_mut()
            .filter(|p| p.kind != PaneKind::Band && p.state == PaneState::Running)
            .nth(index)
        {
            pane.state = PaneState::Idle;
            pane.done_at = Some(now);
        }
    }

    fn close(&mut self, pane_id: &str) {
        let pane = self
            .panes
            .iter()
            .position(|p| p.pane_id == pane_id)
            .unwrap();
        let pane = self.panes.remove(pane);
        self.sim.close(&pane.block).unwrap();
        assert_eq!(
            Layout::prune(&self.sim.view(), &self.panes),
            Vec::<String>::new()
        );
        self.equalize();
    }

    fn close_nth(&mut self, index: usize) {
        if let Some(id) = self.panes.get(index).map(|p| p.pane_id.clone()) {
            self.close(&id);
        }
    }

    /// Hosts exit 15 s after their child.
    fn tick(&mut self, ms: u64) {
        self.now += ms;
        let expired: Vec<String> = self
            .panes
            .iter()
            .filter(|p| {
                p.done_at
                    .is_some_and(|done| self.now - done >= Layout::CLOSE_MS)
            })
            .map(|p| p.pane_id.clone())
            .collect();
        for id in expired {
            self.close(&id);
        }
    }

    fn rect(&self, block: &str) -> Rect {
        self.sim
            .view()
            .tree_of(ANCHOR)
            .unwrap()
            .rect(block)
            .unwrap()
    }

    fn column(&self, col: Column) -> Vec<Rect> {
        self.panes
            .iter()
            .filter(|p| Layout::column(p.kind) == Some(col))
            .map(|p| self.rect(&p.block))
            .collect()
    }

    fn check(&self) {
        let agent = self.rect(ANCHOR);
        let l = self.column(Column::L);
        let r = self.column(Column::R);
        // The agent and each right column share the width equally.
        let columns = usize::from(!l.is_empty()) + usize::from(!r.is_empty());
        let width = if self.panes.is_empty() {
            1.0
        } else {
            1.0 / (1 + columns.max(1)) as f64
        };
        assert!((agent.w - width).abs() < 0.01, "agent width {}", agent.w);
        if let (Some(l), Some(r)) = (l.first(), r.first()) {
            assert!((l.w - r.w).abs() < 0.01, "right columns {} {}", l.w, r.w);
        }
        let band = self
            .panes
            .iter()
            .find(|p| p.kind == PaneKind::Band)
            .map(|p| self.rect(&p.block));
        let below_band = band.map_or(1.0, |band| 1.0 - band.h);
        for col in [&l, &r] {
            if let Some(first) = col.first() {
                for rect in col.iter() {
                    assert!((rect.x - first.x).abs() < EPS && (rect.w - first.w).abs() < EPS);
                    assert!((rect.h - first.h).abs() <= 0.01, "heights {col:?}");
                }
                let total: f64 = col.iter().map(|rect| rect.h).sum();
                assert!((total - below_band).abs() < EPS, "column fills {total}");
                assert!(first.x >= agent.x + agent.w - EPS);
            }
        }
        if let (Some(l), Some(r)) = (l.first(), r.first()) {
            assert!(l.x + l.w <= r.x + EPS, "L left of R");
        }
        if let Some(band) = band {
            assert!(band.y.abs() < EPS && band.x >= agent.x + agent.w - EPS);
            assert!((band.x + band.w - 1.0).abs() < EPS);
            if !l.is_empty() || !r.is_empty() {
                // The band is one more pane on top of the taller column.
                let share = 1.0 / (1 + l.len().max(r.len())) as f64;
                assert!((band.h - share).abs() < 0.01, "band height {}", band.h);
                assert!(l.iter().chain(&r).all(|c| c.y >= band.h - EPS));
            }
        }
    }
}

#[test]
fn the_first_child_takes_half_the_width_and_a_second_column_a_third() {
    let mut world = World::new();
    assert_eq!(
        world.open(PaneKind::Service, None),
        LayoutOp::Split {
            target: ANCHOR.to_owned(),
            side: Side::Right,
            ratio: 50,
        }
    );
    assert!((world.rect(ANCHOR).w - 0.5).abs() < EPS);
    world.open(PaneKind::Agent, None);
    world.check();
    assert!((world.rect(ANCHOR).w - 1.0 / 3.0).abs() < EPS);
}

#[test]
fn children_stack_below_the_band_which_counts_as_one_pane() {
    let mut world = World::new();
    world.band();
    let band = world.panes[0].block.clone();
    assert_eq!(
        world.open(PaneKind::Agent, None),
        LayoutOp::Split {
            target: band,
            side: Side::Below,
            ratio: 50,
        }
    );
    world.check();
    world.open(PaneKind::Agent, None);
    world.check();
    // Three panes in one column: the band and two agents, a third each.
    assert!((world.rect(&world.panes[0].block).h - 1.0 / 3.0).abs() < EPS);
}

#[test]
fn odd_counts_split_by_leaves_so_rounding_favors_the_first_pane() {
    let mut world = World::new();
    for _ in 0..3 {
        world.open(PaneKind::Agent, None);
    }
    world.check();
    let ops = Layout::plan_equalize(&world.sim.view(), &world.panes, ANCHOR);
    assert!(ops.is_empty());
    for rect in world.column(Column::L) {
        assert!((rect.h - 1.0 / 3.0).abs() < EPS);
    }
}

#[test]
fn a_kind_goes_below_the_last_pane_of_its_column() {
    let mut world = World::new();
    world.open(PaneKind::Agent, None);
    world.open(PaneKind::Agent, None);
    let last = world.panes[1].block.clone();
    assert_eq!(
        world.open(PaneKind::Ask, None),
        LayoutOp::Split {
            target: last,
            side: Side::Below,
            ratio: 50,
        }
    );
    world.check();
    for rect in world.column(Column::L) {
        assert!((rect.h - 1.0 / 3.0).abs() < EPS);
    }
}

#[test]
fn a_new_column_wraps_the_split_holding_the_other_one() {
    let mut world = World::new();
    world.open(PaneKind::Service, None);
    world.open(PaneKind::Init, None);
    let LayoutOp::NewSplit {
        dir, side, ratio, ..
    } = world.open(PaneKind::Agent, None)
    else {
        panic!("expected a new split");
    };
    assert_eq!((dir, side, ratio), (Dir::Horizontal, Place::Before, None));
    world.check();
    // A single pane in the other column is split directly.
    let mut world = World::new();
    world.open(PaneKind::Agent, None);
    let agent = world.panes[0].block.clone();
    assert_eq!(
        world.open(PaneKind::Service, None),
        LayoutOp::Split {
            target: agent,
            side: Side::Right,
            ratio: 50,
        }
    );
    world.check();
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
fn the_band_goes_above_one_child_or_around_several() {
    let mut world = World::new();
    world.open(PaneKind::Agent, None);
    let child = world.panes[0].block.clone();
    assert_eq!(
        Layout::plan_band(&world.sim.view(), &world.panes, ANCHOR).unwrap(),
        [LayoutOp::Split {
            target: child,
            side: Side::Above,
            ratio: 50,
        }]
    );
    world.open(PaneKind::Service, None);
    let ops = Layout::plan_band(&world.sim.view(), &world.panes, ANCHOR).unwrap();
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
        Layout::plan_band(&world.sim.view(), &world.panes, ANCHOR)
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
    assert!((band.h - 1.0).abs() < EPS && (band.w - 0.5).abs() < EPS);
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

#[derive(Clone, Debug)]
enum Step {
    Open(PaneKind, Option<u8>),
    Band,
    Done(usize),
    Close(usize),
    Tick(u64),
}

fn step() -> impl Strategy<Value = Step> {
    let kind = prop_oneof![
        Just(PaneKind::Agent),
        Just(PaneKind::Agent),
        Just(PaneKind::Ask),
        Just(PaneKind::Service),
        Just(PaneKind::Init),
    ];
    prop_oneof![
        4 => (kind, proptest::option::of(0u8..4)).prop_map(|(k, key)| Step::Open(k, key)),
        1 => Just(Step::Band),
        2 => (0usize..8).prop_map(Step::Done),
        1 => (0usize..8).prop_map(Step::Close),
        2 => (0u64..16_000).prop_map(Step::Tick),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// §13.6: equal widths for the agent and the right columns, L left of R, equal heights per
    /// column with the band as one more pane on top, reuse only within 12 s (asserted in
    /// `World::open`), and no label read.
    #[test]
    fn random_open_done_close_sequences_keep_the_layout_invariants(
        steps in proptest::collection::vec(step(), 1..40)
    ) {
        let mut world = World::new();
        for step in steps {
            match step {
                Step::Open(kind, key) => {
                    let key = key.map(|k| format!("k{k}"));
                    world.open(kind, key.as_deref());
                }
                Step::Band => world.band(),
                Step::Done(index) => world.done(index),
                Step::Close(index) => world.close_nth(index),
                Step::Tick(ms) => world.tick(ms),
            }
            world.check();
        }
    }
}
