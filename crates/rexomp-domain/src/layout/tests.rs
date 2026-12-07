use proptest::prelude::*;

use super::sim::Sim;
use super::{Arrangement, Dir, Fit, Layout, LayoutOp, OpenReq, Place, Rect, SubagentLayout};
use crate::ports::Side;
use crate::state::{Column, Pane, PaneKind, PaneState};

const ANCHOR: &str = "block:agent";
const EPS: f64 = 1e-6;
const PERCENT: u8 = Layout::DEFAULT_AGENT_COLUMN_PERCENT;
const STRIP: u8 = 10;
const COLUMN: Fit = Fit {
    arrangement: Arrangement::Column,
    percent: PERCENT,
    narrow_percent: PERCENT,
    strip_percent: STRIP,
    tab_rows: None,
};
const TOP: Fit = Fit {
    arrangement: Arrangement::Top,
    ..COLUMN
};

fn row(pane_id: &str, block: &str, kind: PaneKind) -> Pane {
    Pane {
        pane_id: pane_id.to_owned(),
        block: block.to_owned(),
        anchor: ANCHOR.to_owned(),
        col: Layout::column(kind, Arrangement::Column),
        kind,
        label: format!("label of {pane_id}"),
        key: None,
        rows: None,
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
    fit: Fit,
}

impl World {
    fn new() -> World {
        World::with(COLUMN)
    }

    fn with(fit: Fit) -> World {
        World {
            sim: Sim::new("session:s", "window:w", ANCHOR),
            panes: Vec::new(),
            now: 1_000_000,
            next: 0,
            fit,
        }
    }

    fn open(&mut self, kind: PaneKind, key: Option<&str>) -> LayoutOp {
        let view = self.sim.view();
        let request = req(kind, key);
        let ops = Layout::plan_open(&view, &self.panes, &request, self.now, self.fit).unwrap();
        // P3: the plan never depends on labels.
        let mut relabelled = self.panes.clone();
        for pane in &mut relabelled {
            pane.label = format!("Agent {} service init ask band", pane.pane_id.len());
        }
        assert_eq!(
            Layout::plan_open(&view, &relabelled, &request, self.now, self.fit).unwrap(),
            ops
        );
        let (op, keep) = match ops.as_slice() {
            [op] => (op.clone(), None),
            [op, keep @ LayoutOp::Keep { .. }] => (op.clone(), Some(keep.clone())),
            other => panic!("unexpected plan {other:?}"),
        };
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
                let col = Layout::column(
                    kind,
                    Layout::arrangement(&view, &self.panes, ANCHOR, self.fit.arrangement),
                );
                let block = self.sim.apply(placement).unwrap().unwrap();
                self.next += 1;
                let mut pane = row(&format!("p{}", self.next), &block, kind);
                pane.key = key.map(str::to_owned);
                pane.col = col;
                pane.created_at = self.now;
                self.panes.push(pane);
                self.equalize();
                self.kept(&block, keep.as_ref());
            }
        }
        op
    }

    fn band(&mut self) {
        self.stack("band", None);
    }

    fn stack(&mut self, key: &str, rows: Option<u16>) {
        let ops = Layout::plan_band(&self.sim.view(), &self.panes, ANCHOR, Some(key)).unwrap();
        if let Some(op) = ops.first() {
            let block = self.sim.apply(op).unwrap().unwrap();
            let mut pane = row(key, &block, PaneKind::Band);
            pane.key = Some(key.to_owned());
            pane.rows = rows;
            self.panes.push(pane);
            self.equalize();
            self.kept(&block, ops.get(1));
        }
    }

    /// Equalize never undoes a new column's planned width.
    fn kept(&self, block: &str, keep: Option<&LayoutOp>) {
        if let Some(keep) = keep {
            assert_eq!(Layout::plan_keep(&self.sim.view(), block, keep), None);
        }
    }

    fn equalize(&mut self) {
        for op in Layout::plan_equalize(&self.sim.view(), &self.panes, ANCHOR, self.fit) {
            self.sim.apply(&op).unwrap();
        }
        assert_eq!(
            Layout::plan_equalize(&self.sim.view(), &self.panes, ANCHOR, self.fit),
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
            .filter(|p| p.col == Some(col))
            .map(|p| self.rect(&p.block))
            .collect()
    }

    fn check(&self) {
        let anchor = self.rect(ANCHOR);
        let l = self.column(Column::L);
        let command = self.column(Column::Command);
        let r = self.column(Column::R);
        let mut bands: Vec<Rect> = self
            .panes
            .iter()
            .filter(|p| p.kind == PaneKind::Band)
            .map(|p| self.rect(&p.block))
            .collect();
        bands.sort_by(|a, b| a.y.total_cmp(&b.y));
        let anchor_right = anchor.x + anchor.w;
        assert!(anchor.x.abs() < EPS, "anchor at the left edge");
        let stack = self.column(Column::Stack);
        let home = if stack.is_empty() { 1.0 } else { 0.5 };
        assert!(
            (anchor.y + anchor.h - 1.0).abs() < EPS && (anchor.h - home).abs() < 0.01,
            "anchor height {}",
            anchor.h
        );
        assert!(stack.iter().all(|rect| {
            (rect.x - anchor.x).abs() < EPS
                && (rect.w - anchor.w).abs() < EPS
                && rect.y + rect.h <= anchor.y + EPS
                && (rect.h - 0.5 / stack.len() as f64).abs() < 0.01
        }));
        let column: f64 = stack.iter().map(|rect| rect.h).sum::<f64>() + anchor.h;
        assert!((column - 1.0).abs() < EPS, "anchor column fills {column}");
        assert!(l.iter().all(|agent| (agent.x - anchor_right).abs() < EPS));
        let agents_right = l.first().map_or(anchor_right, |agent| agent.x + agent.w);
        assert!(
            command
                .iter()
                .all(|rect| (rect.x - agents_right).abs() < EPS)
        );
        let command_right = command.first().map_or(agents_right, |rect| rect.x + rect.w);
        let below_band = 1.0 - bands.iter().map(|band| band.h).sum::<f64>();
        [(&l, 1.0), (&command, 1.0), (&r, below_band)]
            .iter()
            .filter_map(|(col, total)| col.first().map(|first| (col, first, total)))
            .for_each(|(col, first, total)| {
                assert!(col.iter().all(|rect| {
                    (rect.x - first.x).abs() < EPS
                        && (rect.w - first.w).abs() < EPS
                        && (rect.h - first.h).abs() <= 0.01
                }));
                let sum: f64 = col.iter().map(|rect| rect.h).sum();
                assert!((sum - total).abs() < EPS, "column fills {sum}");
            });
        assert!(r.iter().all(|rect| {
            (rect.x - command_right).abs() < EPS && (rect.x + rect.w - 1.0).abs() < EPS
        }));
        let share = 1.0 / (bands.len() + r.len()) as f64;
        let top = bands.iter().fold(0.0, |top, band| {
            assert!((band.y - top).abs() < EPS && (band.x - command_right).abs() < EPS);
            assert!((band.x + band.w - 1.0).abs() < EPS);
            assert!(
                self.fit.tab_rows.is_some() || (band.h - share).abs() < 0.01,
                "band height {}",
                band.h
            );
            top + band.h
        });
        assert!(r.iter().all(|c| c.y >= top - EPS));
    }
}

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

#[derive(Clone, Debug)]
enum Step {
    Open(PaneKind, Option<u8>),
    Band(u8),
    Done(usize),
    Close(usize),
    Tick(u64),
}

fn step() -> impl Strategy<Value = Step> {
    let kind = prop_oneof![
        Just(PaneKind::Agent),
        Just(PaneKind::Agent),
        Just(PaneKind::Ask),
        Just(PaneKind::Onboarding),
        Just(PaneKind::Service),
        Just(PaneKind::Init),
    ];
    prop_oneof![
        4 => (kind, proptest::option::of(0u8..4)).prop_map(|(k, key)| Step::Open(k, key)),
        1 => (0u8..3).prop_map(Step::Band),
        2 => (0usize..8).prop_map(Step::Done),
        1 => (0usize..8).prop_map(Step::Close),
        2 => (0u64..16_000).prop_map(Step::Tick),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// §13.6: the anchor leftmost and full height, the agent column right next to it and full
    /// height, the command column after it, then the right area, equal heights per column with
    /// the band stack as more panes on top of R, reuse only within 12 s (asserted in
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
                Step::Band(key) => world.stack(&format!("band{key}"), None),
                Step::Done(index) => world.done(index),
                Step::Close(index) => world.close_nth(index),
                Step::Tick(ms) => world.tick(ms),
            }
            world.check();
        }
    }
}
