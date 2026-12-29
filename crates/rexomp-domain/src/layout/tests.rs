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

mod arrangements;
mod invariants;
mod placement;
mod reuse;
mod showing;
mod widths;
