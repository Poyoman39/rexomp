//! Layout planner (§13, Spec §4.2–§4.3): where a child pane goes, which done pane it reuses and
//! how each column is equalized, as pure plans over a Rex session view and the pane rows.
//!
//! Only IDs and the recorded kind are read (P3): labels travel to Rex but never decide anything.

pub mod sim;

#[cfg(test)]
mod tests;

use crate::ports::Side;
use crate::state::{Column, Pane, PaneKind, PaneState};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Rex's split direction: `Horizontal` puts the parts side by side, `Vertical` one above the other.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dir {
    Horizontal,
    Vertical,
}

impl Dir {
    pub fn as_str(self) -> &'static str {
        match self {
            Dir::Horizontal => "horizontal",
            Dir::Vertical => "vertical",
        }
    }
}

/// Which part of a new split the new blocks take: the left or top part, or the right or bottom one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    Before,
    After,
}

impl Place {
    pub fn as_str(self) -> &'static str {
        match self {
            Place::Before => "before",
            Place::After => "after",
        }
    }
}

/// A node of a window's tiled layout (`session.view`).
#[derive(Clone, PartialEq, Debug)]
pub enum Node {
    Leaf {
        block: String,
        rect: Rect,
    },
    Split {
        id: String,
        dir: Dir,
        /// The before part's fraction.
        ratio: f64,
        before: Box<Node>,
        after: Box<Node>,
    },
}

impl Node {
    /// Leaves in layout order.
    pub fn leaves(&self) -> Vec<(&str, Rect)> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect<'a>(&'a self, out: &mut Vec<(&'a str, Rect)>) {
        match self {
            Node::Leaf { block, rect } => out.push((block, *rect)),
            Node::Split { before, after, .. } => {
                before.collect(out);
                after.collect(out);
            }
        }
    }

    pub fn contains(&self, block: &str) -> bool {
        match self {
            Node::Leaf { block: leaf, .. } => leaf == block,
            Node::Split { before, after, .. } => before.contains(block) || after.contains(block),
        }
    }

    pub fn rect(&self, block: &str) -> Option<Rect> {
        match self {
            Node::Leaf { block: leaf, rect } => (leaf == block).then_some(*rect),
            Node::Split { before, after, .. } => before.rect(block).or_else(|| after.rect(block)),
        }
    }

    /// The split whose leaves are exactly `blocks`, in any order.
    fn split_holding(&self, blocks: &[&str]) -> Option<&str> {
        let Node::Split {
            id, before, after, ..
        } = self
        else {
            return None;
        };
        let leaves = self.leaves();
        if leaves.len() == blocks.len() && leaves.iter().all(|(b, _)| blocks.contains(b)) {
            return Some(id);
        }
        before
            .split_holding(blocks)
            .or_else(|| after.split_holding(blocks))
    }

    fn splits<'a>(&'a self, out: &mut Vec<SplitRef<'a>>) {
        if let Node::Split {
            dir,
            ratio,
            before,
            after,
            ..
        } = self
        {
            out.push(SplitRef {
                dir: *dir,
                ratio: *ratio,
                before: before.leaves().into_iter().map(|(b, _)| b).collect(),
                after: after.leaves().into_iter().map(|(b, _)| b).collect(),
            });
            before.splits(out);
            after.splits(out);
        }
    }
}

struct SplitRef<'a> {
    dir: Dir,
    ratio: f64,
    before: Vec<&'a str>,
    after: Vec<&'a str>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ViewWindow {
    pub window_id: String,
    /// Every block of the window, floating layers included.
    pub blocks: Vec<String>,
    /// The tiled layer's layout.
    pub layout: Option<Node>,
}

/// `session.view`: a session's windows and layouts at one revision.
#[derive(Clone, PartialEq, Debug)]
pub struct RexView {
    pub session_id: String,
    pub revision: u64,
    pub windows: Vec<ViewWindow>,
}

impl RexView {
    pub fn alive(&self, block: &str) -> bool {
        self.windows
            .iter()
            .any(|window| window.blocks.iter().any(|b| b == block))
    }

    /// The tiled layout holding `block`.
    pub fn tree_of(&self, block: &str) -> Option<&Node> {
        self.windows
            .iter()
            .filter_map(|window| window.layout.as_ref())
            .find(|tree| tree.contains(block))
    }
}

/// A child pane to open beside `anchor`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OpenReq {
    pub anchor: String,
    pub kind: PaneKind,
    /// Reclaims the same pane on rerun (a subagent's session id).
    pub key: Option<String>,
    /// A band's height share; `BAND_PCT` when unset.
    pub band_pct: Option<u8>,
}

/// One Rex action. The executor adds the label and the host command (§13.4).
#[derive(Clone, PartialEq, Debug)]
pub enum LayoutOp {
    /// `rex split -b target --split side --ratio ratio`: the new block gets `ratio` percent.
    Split {
        target: String,
        side: Side,
        ratio: u8,
    },
    /// `session.new_split` beside a whole split; `ratio` is the before part's fraction.
    NewSplit {
        anchor: String,
        dir: Dir,
        side: Place,
        ratio: Option<f64>,
    },
    /// Hand the done pane over to the new child.
    Handoff { pane: String },
    /// `session.resize_pane`; `ratio` is the before part's fraction.
    Resize {
        before: String,
        after: String,
        dir: Dir,
        ratio: f64,
    },
    /// The same key's pane is still running: nothing to do.
    Noop { pane: String },
}

#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
pub enum PlanError {
    #[error("block {0} is not in the session's layout")]
    AnchorMissing(String),
}

/// A pane's children beside its anchor: each column top to bottom, and the band.
struct Children<'a> {
    l: Vec<(&'a Pane, Rect)>,
    r: Vec<(&'a Pane, Rect)>,
    band: Option<&'a Pane>,
}

impl Children<'_> {
    fn column(&self, col: Column) -> &[(&Pane, Rect)] {
        match col {
            Column::L => &self.l,
            Column::R => &self.r,
        }
    }

    fn is_empty(&self) -> bool {
        self.l.is_empty() && self.r.is_empty()
    }
}

pub struct Layout;

impl Layout {
    /// The agent keeps 60%: the first child gets 40.
    pub const CHILDREN_PCT: u8 = 40;
    /// The band keeps 35% of the right area.
    pub const BAND_PCT: u8 = 35;
    /// A done agent pane may be handed over this long after it finished…
    pub const REUSE_MS: u64 = 12_000;
    /// …and its host exits at 15 s, so a handoff never races the close (Spec lesson 12).
    pub const CLOSE_MS: u64 = 15_000;
    /// Equalize after a close waits out Rex's close animation.
    pub const EQUALIZE_DELAY_MS: u64 = 1_000;
    /// Resizes closer than this to the target are skipped.
    const TOLERANCE: f64 = 0.005;

    /// The column of a kind; the band has none.
    pub fn column(kind: PaneKind) -> Option<Column> {
        match kind {
            PaneKind::Agent | PaneKind::Ask => Some(Column::L),
            PaneKind::Service | PaneKind::Init => Some(Column::R),
            PaneKind::Band => None,
        }
    }

    fn children<'a>(tree: &Node, panes: &'a [Pane], anchor: &str) -> Children<'a> {
        let mut children = Children {
            l: Vec::new(),
            r: Vec::new(),
            band: None,
        };
        for pane in panes.iter().filter(|p| p.anchor == anchor) {
            let Some(rect) = tree.rect(&pane.block) else {
                continue;
            };
            match Self::column(pane.kind) {
                Some(Column::L) => children.l.push((pane, rect)),
                Some(Column::R) => children.r.push((pane, rect)),
                None => children.band = Some(pane),
            }
        }
        for column in [&mut children.l, &mut children.r] {
            column.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
        }
        children
    }

    /// The pane `req` reuses (Spec §4.2 rule 1): only agents reuse; the same key's pane first,
    /// else the agent pane of this anchor done the longest, within [`Self::REUSE_MS`].
    pub fn reusable(view: &RexView, panes: &[Pane], req: &OpenReq, now: u64) -> Option<LayoutOp> {
        if req.kind != PaneKind::Agent {
            return None;
        }
        let recent = |pane: &Pane| {
            pane.state == PaneState::Idle
                && pane
                    .done_at
                    .is_some_and(|done| now.saturating_sub(done) < Self::REUSE_MS)
        };
        let candidates: Vec<&Pane> = panes
            .iter()
            .filter(|p| p.kind == PaneKind::Agent && p.anchor == req.anchor)
            .filter(|p| p.state != PaneState::Closing && view.alive(&p.block))
            .collect();
        if let Some(own) = req
            .key
            .as_ref()
            .and_then(|key| candidates.iter().find(|p| p.key.as_ref() == Some(key)))
        {
            if own.state == PaneState::Running {
                return Some(LayoutOp::Noop {
                    pane: own.pane_id.clone(),
                });
            }
            if recent(own) {
                return Some(LayoutOp::Handoff {
                    pane: own.pane_id.clone(),
                });
            }
        }
        candidates
            .into_iter()
            .filter(|p| recent(p))
            .min_by_key(|p| (p.done_at, p.created_at))
            .map(|p| LayoutOp::Handoff {
                pane: p.pane_id.clone(),
            })
    }

    /// Where `req` goes (Spec §4.2): one op, a reuse or a placement. The executor equalizes
    /// against the next view.
    pub fn plan_open(
        view: &RexView,
        panes: &[Pane],
        req: &OpenReq,
        now: u64,
    ) -> Result<Vec<LayoutOp>, PlanError> {
        let Some(column) = Self::column(req.kind) else {
            return Self::plan_band(
                view,
                panes,
                &req.anchor,
                req.band_pct.unwrap_or(Self::BAND_PCT),
            );
        };
        if let Some(reuse) = Self::reusable(view, panes, req, now) {
            return Ok(vec![reuse]);
        }
        let tree = view
            .tree_of(&req.anchor)
            .ok_or_else(|| PlanError::AnchorMissing(req.anchor.clone()))?;
        let children = Self::children(tree, panes, &req.anchor);
        if children.is_empty() {
            let op = match children.band {
                Some(band) => LayoutOp::Split {
                    target: band.block.clone(),
                    side: Side::Below,
                    ratio: 100 - band.band_pct.unwrap_or(Self::BAND_PCT).clamp(10, 90),
                },
                None => LayoutOp::Split {
                    target: req.anchor.clone(),
                    side: Side::Right,
                    ratio: Self::CHILDREN_PCT,
                },
            };
            return Ok(vec![op]);
        }
        if let Some((last, _)) = children.column(column).last() {
            return Ok(vec![LayoutOp::Split {
                target: last.block.clone(),
                side: Side::Below,
                ratio: 50,
            }]);
        }
        let other = children.column(match column {
            Column::L => Column::R,
            Column::R => Column::L,
        });
        let blocks: Vec<&str> = other.iter().map(|(p, _)| p.block.as_str()).collect();
        let op = match tree.split_holding(&blocks) {
            Some(split) => LayoutOp::NewSplit {
                anchor: split.to_owned(),
                dir: Dir::Horizontal,
                side: match column {
                    Column::L => Place::Before,
                    Column::R => Place::After,
                },
                ratio: None,
            },
            None => LayoutOp::Split {
                target: blocks[0].to_owned(),
                side: match column {
                    Column::L => Side::Left,
                    Column::R => Side::Right,
                },
                ratio: 50,
            },
        };
        Ok(vec![op])
    }

    /// Equal heights in each column (Spec §4.2 rule 5): every vertical split whose leaves all
    /// belong to one column gets `before leaves / all leaves`.
    pub fn plan_equalize(view: &RexView, panes: &[Pane], anchor: &str) -> Vec<LayoutOp> {
        let Some(tree) = view.tree_of(anchor) else {
            return Vec::new();
        };
        let children = Self::children(tree, panes, anchor);
        let mut splits = Vec::new();
        tree.splits(&mut splits);
        let mut ops = Vec::new();
        for column in [Column::L, Column::R] {
            let blocks: Vec<&str> = children
                .column(column)
                .iter()
                .map(|(p, _)| p.block.as_str())
                .collect();
            for split in &splits {
                let inside = |side: &[&str]| side.iter().all(|b| blocks.contains(b));
                if split.dir != Dir::Vertical || !inside(&split.before) || !inside(&split.after) {
                    continue;
                }
                let total = split.before.len() + split.after.len();
                let ratio = split.before.len() as f64 / total as f64;
                if (ratio - split.ratio).abs() > Self::TOLERANCE {
                    ops.push(LayoutOp::Resize {
                        before: split.before[0].to_owned(),
                        after: split.after[0].to_owned(),
                        dir: Dir::Vertical,
                        ratio,
                    });
                }
            }
        }
        ops
    }

    /// The band (dashboard or Work pane) at the top of the right area (§13.3, Spec §4.3).
    /// Nothing when the anchor already has one.
    pub fn plan_band(
        view: &RexView,
        panes: &[Pane],
        anchor: &str,
        pct: u8,
    ) -> Result<Vec<LayoutOp>, PlanError> {
        let pct = pct.clamp(10, 90);
        let tree = view
            .tree_of(anchor)
            .ok_or_else(|| PlanError::AnchorMissing(anchor.to_owned()))?;
        let children = Self::children(tree, panes, anchor);
        if children.band.is_some() {
            return Ok(Vec::new());
        }
        let mut all: Vec<(&Pane, Rect)> = children.l.iter().chain(&children.r).copied().collect();
        all.sort_by(|a, b| a.1.y.total_cmp(&b.1.y).then(a.1.x.total_cmp(&b.1.x)));
        let blocks: Vec<&str> = all.iter().map(|(p, _)| p.block.as_str()).collect();
        let op = match blocks.as_slice() {
            [] => LayoutOp::Split {
                target: anchor.to_owned(),
                side: Side::Right,
                ratio: Self::CHILDREN_PCT,
            },
            [only] => LayoutOp::Split {
                target: (*only).to_owned(),
                side: Side::Above,
                ratio: pct,
            },
            [first, ..] => match tree.split_holding(&blocks) {
                Some(split) => LayoutOp::NewSplit {
                    anchor: split.to_owned(),
                    dir: Dir::Vertical,
                    side: Place::Before,
                    ratio: Some(f64::from(pct) / 100.0),
                },
                None => LayoutOp::Split {
                    target: (*first).to_owned(),
                    side: Side::Above,
                    ratio: pct,
                },
            },
        };
        Ok(vec![op])
    }

    /// Rows of this view's session whose pane is gone: the anchor is alive here but the block
    /// is not. Rows of other sessions are left alone; rows anchored at a dead block go at respawn.
    pub fn prune(view: &RexView, panes: &[Pane]) -> Vec<String> {
        panes
            .iter()
            .filter(|p| view.alive(&p.anchor) && !view.alive(&p.block))
            .map(|p| p.pane_id.clone())
            .collect()
    }
}
