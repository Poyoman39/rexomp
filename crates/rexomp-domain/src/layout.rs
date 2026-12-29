//! Layout planner (§13, Spec §4.2–§4.3): where a child pane goes, which done pane it reuses and
//! how each column is equalized, as pure plans over a Rex session view and the pane rows.
//!
//! Only IDs and the recorded kind are read (P3): labels travel to Rex but never decide anything.

#[cfg(any(test, feature = "test-support"))]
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
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SubagentLayout {
    #[default]
    Auto,
    Column,
    Top,
}

impl SubagentLayout {
    pub fn from_name(name: &str) -> Option<SubagentLayout> {
        [
            ("auto", SubagentLayout::Auto),
            ("column", SubagentLayout::Column),
            ("top", SubagentLayout::Top),
        ]
        .into_iter()
        .find_map(|(known, layout)| (known == name).then_some(layout))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arrangement {
    Column,
    Top,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Fit {
    pub arrangement: Arrangement,
    pub percent: u8,
    pub narrow_percent: u8,
    pub strip_percent: u8,
    pub tab_rows: Option<u16>,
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
    /// After the placement before it: the `dir` split that took the new block on `side` keeps
    /// `ratio` (the before part's fraction), a new column's width or the strip's height.
    Keep { dir: Dir, side: Place, ratio: f64 },
    /// The same key's pane is still running: nothing to do.
    Noop { pane: String },
}

#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
pub enum PlanError {
    #[error("block {0} is not in the session's layout")]
    AnchorMissing(String),
}

/// Where an existing block goes to show beside its caller.
#[derive(Clone, PartialEq, Debug)]
pub struct Showing {
    pub beside: String,
    pub side: Side,
    pub col: Column,
    /// The pane whose place it takes, to hide once the block is there.
    pub replaces: Option<String>,
    /// A block and the [`LayoutOp::Keep`] of the split around it, as they were before.
    pub keeps: Vec<(String, LayoutOp)>,
}

/// A pane's children beside its anchor: each column top to bottom, and the band stack.
struct Children<'a> {
    anchor: Rect,
    l: Vec<(&'a Pane, Rect)>,
    r: Vec<(&'a Pane, Rect)>,
    stack: Vec<(&'a Pane, Rect)>,
    command: Vec<(&'a Pane, Rect)>,
    bands: Vec<(&'a Pane, Rect)>,
}

impl Children<'_> {
    fn panel(&self) -> Option<&Pane> {
        self.l
            .iter()
            .find_map(|(p, _)| (p.kind == PaneKind::Panel).then_some(*p))
    }

    /// The strip's share of the height in percent: a list with its keys needs more than a view.
    fn strip_percent(&self, fit: Fit) -> u8 {
        if self.panel().is_some() {
            Layout::panel_strip_percent(fit)
        } else {
            fit.strip_percent
        }
    }

    fn column(&self, col: Column) -> &[(&Pane, Rect)] {
        match col {
            Column::L => &self.l,
            Column::R => &self.r,
            Column::Stack => &self.stack,
            Column::Command => &self.command,
        }
    }

    /// L panes over the anchor's width are the strip, else the column; with no L pane, a stack
    /// below the anchor means `top`. Read from x for L panes, as a stack above the anchor moves its y.
    fn placed(&self) -> Option<Arrangement> {
        let strip = self
            .l
            .first()
            .map(|(_, rect)| rect.x + rect.w / 2.0 < self.anchor.x + self.anchor.w);
        let below = self.stack.first().map(|(_, rect)| rect.y > self.anchor.y);
        strip.or(below).map(|top| {
            if top {
                Arrangement::Top
            } else {
                Arrangement::Column
            }
        })
    }

    /// The anchor's column: the anchor first, then its stack top to bottom.
    fn home<'b>(&'b self, anchor: &'b str) -> Vec<&'b str> {
        std::iter::once(anchor)
            .chain(self.stack.iter().map(|(p, _)| p.block.as_str()))
            .collect()
    }
}

pub struct Layout;

impl Layout {
    /// A done agent pane may be handed over this long after it finished…
    pub const REUSE_MS: u64 = 12_000;
    /// …and its host exits at 15 s, so a handoff never races the close (Spec lesson 12).
    pub const CLOSE_MS: u64 = 15_000;
    /// Equalize after a close waits out Rex's close animation.
    pub const EQUALIZE_DELAY_MS: u64 = 1_000;
    /// Resizes closer than this to the target are skipped.
    const TOLERANCE: f64 = 0.005;
    pub const DEFAULT_AGENT_COLUMN_PERCENT: u8 = 18;
    const BAND_PERCENT: u8 = 35;
    const MAX_AGENT_COLUMN_PERCENT: u8 = 50;
    const MIN_AGENT_COLUMNS: u16 = 30;
    const TOP_BELOW_COLUMNS: u16 = 240;
    const STRIP_ROWS: u16 = 6;
    const MAX_STRIP_PERCENT: u8 = 50;
    const PANEL_STRIPS: u8 = 2;
    const REX_DEFAULT_ROWS: u16 = 24;
    const REX_PANE_ROWS: u16 = 4;

    pub fn fit_agent_column_percent(configured: u8, tab_columns: Option<u16>) -> u8 {
        tab_columns
            .filter(|columns| *columns > 0)
            .map_or(configured, |columns| {
                let least = (u32::from(Self::MIN_AGENT_COLUMNS) * 100).div_ceil(u32::from(columns));
                configured
                    .max(u8::try_from(least).unwrap_or(u8::MAX))
                    .min(Self::MAX_AGENT_COLUMN_PERCENT)
            })
    }

    pub fn fit_strip_percent(tab_rows: Option<u16>) -> u8 {
        let rows = tab_rows
            .filter(|rows| *rows > 0)
            .unwrap_or(Self::REX_DEFAULT_ROWS);
        u8::try_from((u32::from(Self::STRIP_ROWS) * 100).div_ceil(u32::from(rows)))
            .unwrap_or(u8::MAX)
            .min(Self::MAX_STRIP_PERCENT)
    }

    fn panel_strip_percent(fit: Fit) -> u8 {
        fit.strip_percent
            .saturating_mul(Self::PANEL_STRIPS)
            .min(Self::MAX_STRIP_PERCENT)
    }

    pub fn fit_arrangement(configured: SubagentLayout, tab_columns: Option<u16>) -> Arrangement {
        match configured {
            SubagentLayout::Column => Arrangement::Column,
            SubagentLayout::Top => Arrangement::Top,
            SubagentLayout::Auto
                if tab_columns
                    .is_some_and(|columns| (1..Self::TOP_BELOW_COLUMNS).contains(&columns)) =>
            {
                Arrangement::Top
            }
            SubagentLayout::Auto => Arrangement::Column,
        }
    }

    pub fn arrangement(
        view: &RexView,
        panes: &[Pane],
        anchor: &str,
        wanted: Arrangement,
    ) -> Arrangement {
        view.tree_of(anchor)
            .and_then(|tree| Self::children(tree, panes, anchor).placed())
            .unwrap_or(wanted)
    }

    pub fn column(kind: PaneKind, arrangement: Arrangement) -> Option<Column> {
        match (kind, arrangement) {
            (PaneKind::Agent | PaneKind::Panel, _)
            | (PaneKind::Onboarding, Arrangement::Column) => Some(Column::L),
            (PaneKind::Ask | PaneKind::Sub, _) => Some(Column::Stack),
            (PaneKind::Service, _) => Some(Column::Command),
            (PaneKind::Onboarding, Arrangement::Top) | (PaneKind::Init, _) => Some(Column::R),
            (PaneKind::Band, _) => None,
        }
    }

    fn children<'a>(tree: &Node, panes: &'a [Pane], anchor: &str) -> Children<'a> {
        let mut children = Children {
            anchor: tree.rect(anchor).unwrap_or_default(),
            l: Vec::new(),
            r: Vec::new(),
            stack: Vec::new(),
            command: Vec::new(),
            bands: Vec::new(),
        };
        for pane in panes.iter().filter(|p| p.anchor == anchor) {
            let Some(rect) = tree.rect(&pane.block) else {
                continue;
            };
            match pane.col {
                Some(Column::L) => children.l.push((pane, rect)),
                Some(Column::R) => children.r.push((pane, rect)),
                Some(Column::Stack) => children.stack.push((pane, rect)),
                Some(Column::Command) => children.command.push((pane, rect)),
                None => children.bands.push((pane, rect)),
            }
        }
        for column in [
            &mut children.l,
            &mut children.r,
            &mut children.stack,
            &mut children.command,
            &mut children.bands,
        ] {
            column.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
        }
        children
    }

    /// The pane `req` reuses (Spec §4.2 rule 1): only agents reuse; the same key's pane first,
    /// else the agent pane of this anchor done the longest, within [`Self::REUSE_MS`]. An anchor
    /// has one panel.
    pub fn reusable(view: &RexView, panes: &[Pane], req: &OpenReq, now: u64) -> Option<LayoutOp> {
        if req.kind == PaneKind::Panel {
            return panes
                .iter()
                .find(|p| {
                    p.kind == PaneKind::Panel
                        && p.anchor == req.anchor
                        && p.state == PaneState::Running
                        && view.alive(&p.block)
                })
                .map(|p| LayoutOp::Noop {
                    pane: p.pane_id.clone(),
                });
        }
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

    /// Where `req` goes (Spec §4.2): a reuse, or a placement followed by a [`LayoutOp::Keep`]
    /// when it opens a new column. The executor equalizes against the next view.
    pub fn plan_open(
        view: &RexView,
        panes: &[Pane],
        req: &OpenReq,
        now: u64,
        fit: Fit,
    ) -> Result<Vec<LayoutOp>, PlanError> {
        if let Some(reuse) = Self::reusable(view, panes, req, now) {
            return Ok(vec![reuse]);
        }
        let tree = view
            .tree_of(&req.anchor)
            .ok_or_else(|| PlanError::AnchorMissing(req.anchor.clone()))?;
        let children = Self::children(tree, panes, &req.anchor);
        let arrangement = children.placed().unwrap_or(fit.arrangement);
        let Some(column) = Self::column(req.kind, arrangement) else {
            return Self::plan_band(view, panes, &req.anchor, req.key.as_deref());
        };
        let strip = column == Column::L && arrangement == Arrangement::Top;
        if let Some((last, _)) = children.column(column).last() {
            return Ok(vec![LayoutOp::Split {
                target: last.block.clone(),
                side: if strip { Side::Right } else { Side::Below },
                ratio: 50,
            }]);
        }
        let home = children.home(&req.anchor);
        let ops = match (column, children.bands.last()) {
            (Column::Stack, _) => vec![LayoutOp::Split {
                target: req.anchor.clone(),
                side: if arrangement == Arrangement::Top {
                    Side::Below
                } else {
                    Side::Above
                },
                ratio: 50,
            }],
            (Column::L, _) if strip => {
                let percent = if req.kind == PaneKind::Panel {
                    Self::panel_strip_percent(fit)
                } else {
                    fit.strip_percent
                };
                Self::beside(tree, &home, Side::Above, f64::from(percent) / 100.0)
            }
            (Column::L, _) => Self::beside(
                tree,
                &home,
                Side::Right,
                Self::fraction_of(tree, &home, f64::from(fit.percent) / 100.0),
            ),
            (Column::R, Some((band, _))) => vec![LayoutOp::Split {
                target: band.block.clone(),
                side: Side::Below,
                ratio: 50,
            }],
            (Column::R, None) => Self::plan_right_area(
                tree,
                &children,
                &req.anchor,
                &[Column::L, Column::Command],
                f64::from(fit.narrow_percent) / 100.0,
            ),
            (Column::Command, _) => Self::plan_right_area(
                tree,
                &children,
                &req.anchor,
                &[Column::L],
                f64::from(fit.narrow_percent) / 100.0,
            ),
        };
        Ok(ops)
    }

    /// Where the existing `block` shows beside `anchor`: in the place of what shows there, else
    /// right below the panel (above the anchor when the panel is the strip), else in the anchor's
    /// own column. `None` when it is already there.
    pub fn plan_show(
        view: &RexView,
        panes: &[Pane],
        anchor: &str,
        block: &str,
        fit: Fit,
    ) -> Result<Option<Showing>, PlanError> {
        let tree = view
            .tree_of(anchor)
            .ok_or_else(|| PlanError::AnchorMissing(anchor.to_owned()))?;
        if tree.contains(block) {
            return Ok(None);
        }
        let children = Self::children(tree, panes, anchor);
        let top = children.placed().unwrap_or(fit.arrangement) == Arrangement::Top;
        let panel = children.panel();
        // Under a panel, an agent pane is a native subagent's view, opened from it.
        let current = children
            .l
            .iter()
            .chain(&children.stack)
            .map(|(p, _)| *p)
            .find(|p| {
                p.kind == PaneKind::Sub || (p.kind == PaneKind::Agent && panel.is_some() && !top)
            });
        let (beside, side, col) = match (current, panel) {
            (Some(current), _) => (
                current.block.as_str(),
                Side::Below,
                current.col.unwrap_or(Column::Stack),
            ),
            (None, Some(panel)) if !top => (panel.block.as_str(), Side::Below, Column::L),
            (None, None) if top => (anchor, Side::Below, Column::Stack),
            (None, _) => (anchor, Side::Above, Column::Stack),
        };
        let fixed = panel.map_or(anchor, |p| p.block.as_str());
        let keeps = [
            (fixed, fixed, Some(Dir::Horizontal)),
            (
                fixed,
                fixed,
                (panel.is_some() && top).then_some(Dir::Vertical),
            ),
            (beside, block, current.map(|_| Dir::Vertical)),
        ]
        .into_iter()
        .filter_map(|(from, to, dir)| Some((to.to_owned(), Self::keep_of(tree, from, dir?)?)))
        .collect();
        Ok(Some(Showing {
            beside: beside.to_owned(),
            side,
            col,
            replaces: current.map(|p| p.pane_id.clone()),
            keeps,
        }))
    }

    /// The [`LayoutOp::Keep`] of the lowest `dir` split around `block`, as it is now.
    pub fn keep_of(tree: &Node, block: &str, dir: Dir) -> Option<LayoutOp> {
        let mut splits = Vec::new();
        tree.splits(&mut splits);
        splits
            .iter()
            .rev()
            .filter(|split| split.dir == dir)
            .find_map(|split| {
                let side = if split.before.contains(&block) {
                    Place::Before
                } else if split.after.contains(&block) {
                    Place::After
                } else {
                    return None;
                };
                Some(LayoutOp::Keep {
                    dir,
                    side,
                    ratio: split.ratio,
                })
            })
    }

    fn width_of(tree: &Node, blocks: &[&str]) -> f64 {
        let rects: Vec<Rect> = blocks.iter().filter_map(|b| tree.rect(b)).collect();
        let left = rects.iter().map(|r| r.x).fold(f64::INFINITY, f64::min);
        let right = rects
            .iter()
            .map(|r| r.x + r.w)
            .fold(f64::NEG_INFINITY, f64::max);
        right - left
    }

    fn fraction_of(tree: &Node, blocks: &[&str], share: f64) -> f64 {
        (share / Self::width_of(tree, blocks)).min(0.5)
    }

    fn to_percent(fraction: f64) -> u8 {
        (fraction * 100.0).round() as u8
    }

    /// The direction, the new part and the before part's fraction of a split giving `fraction`
    /// to a new part on `side`.
    fn cut(side: Side, fraction: f64) -> (Dir, Place, f64) {
        match side {
            Side::Left => (Dir::Horizontal, Place::Before, fraction),
            Side::Right => (Dir::Horizontal, Place::After, 1.0 - fraction),
            Side::Above => (Dir::Vertical, Place::Before, fraction),
            Side::Below => (Dir::Vertical, Place::After, 1.0 - fraction),
        }
    }

    /// A new column on `side` of `target`, taking `percent` of it, and the [`LayoutOp::Keep`]
    /// of its width.
    fn split_keeping(target: &str, side: Side, percent: u8) -> Vec<LayoutOp> {
        let (dir, side_of_new, ratio) = Self::cut(side, f64::from(percent) / 100.0);
        vec![
            LayoutOp::Split {
                target: target.to_owned(),
                side,
                ratio: percent,
            },
            LayoutOp::Keep {
                dir,
                side: side_of_new,
                ratio,
            },
        ]
    }

    /// A new column beside the whole split `anchor`, and the [`LayoutOp::Keep`] of its width.
    fn new_split_keeping(anchor: &str, (dir, side, ratio): (Dir, Place, f64)) -> Vec<LayoutOp> {
        vec![
            LayoutOp::NewSplit {
                anchor: anchor.to_owned(),
                dir,
                side,
                ratio: Some(ratio),
            },
            LayoutOp::Keep { dir, side, ratio },
        ]
    }

    /// A new pane on `side` of the whole anchor column (`home`, anchor first), taking `fraction`
    /// of it; a split of the anchor alone when it has no stack.
    fn beside(tree: &Node, home: &[&str], side: Side, fraction: f64) -> Vec<LayoutOp> {
        match tree.split_holding(home) {
            Some(split) => Self::new_split_keeping(split, Self::cut(side, fraction)),
            None => Self::split_keeping(home[0], side, Self::to_percent(fraction)),
        }
    }

    fn plan_right_area(
        tree: &Node,
        children: &Children<'_>,
        anchor: &str,
        columns: &[Column],
        share: f64,
    ) -> Vec<LayoutOp> {
        let area: Vec<&str> = children
            .home(anchor)
            .into_iter()
            .chain(
                columns
                    .iter()
                    .flat_map(|col| children.column(*col).iter().map(|(p, _)| p.block.as_str())),
            )
            .collect();
        match tree.split_holding(&area) {
            Some(split) => Self::new_split_keeping(
                split,
                (
                    Dir::Horizontal,
                    Place::After,
                    1.0 - Self::fraction_of(tree, &area, share),
                ),
            ),
            None => {
                let target = columns
                    .iter()
                    .rev()
                    .find_map(|col| children.column(*col).first())
                    .map_or(anchor, |(p, _)| p.block.as_str());
                Self::split_keeping(
                    target,
                    Side::Right,
                    Self::to_percent(Self::fraction_of(tree, &[target], share)),
                )
            }
        }
    }

    /// The resize putting back the ratio `keep` planned for the split that took `block`: the
    /// lowest split of its direction with `block` on its side. The Rex app may resize a new
    /// split after rexomp's own call; splits that were there before are never touched.
    pub fn plan_keep(view: &RexView, block: &str, keep: &LayoutOp) -> Option<LayoutOp> {
        let LayoutOp::Keep { dir, side, ratio } = keep else {
            return None;
        };
        let mut splits = Vec::new();
        view.tree_of(block)?.splits(&mut splits);
        splits
            .iter()
            .rev()
            .find(|split| {
                let part = match side {
                    Place::Before => &split.before,
                    Place::After => &split.after,
                };
                split.dir == *dir && part.contains(&block)
            })
            .filter(|split| (split.ratio - ratio).abs() > Self::TOLERANCE)
            .map(|split| LayoutOp::Resize {
                before: split.before[0].to_owned(),
                after: split.after[0].to_owned(),
                dir: *dir,
                ratio: *ratio,
            })
    }

    /// Heights only (Spec §4.2 rule 5, simplified): widths are set when a column is created and
    /// never resized here. Every pane of a column gets the same height. The right area is the band
    /// stack on top of column R: a band asking for `rows` keeps them (plus Rex's chrome) when the
    /// tab's rows are known, and the other panes share the rest. The anchor keeps half of its own
    /// column's height and its stack shares the other half. Ratios are the before part's leaf
    /// count over all leaves, so Rex's rounding leaves any spare cell to the first pane.
    pub fn plan_equalize(view: &RexView, panes: &[Pane], anchor: &str, fit: Fit) -> Vec<LayoutOp> {
        let Some(tree) = view.tree_of(anchor) else {
            return Vec::new();
        };
        let children = Self::children(tree, panes, anchor);
        let top = children.placed() == Some(Arrangement::Top);
        let l: Vec<&str> = children.l.iter().map(|(p, _)| p.block.as_str()).collect();
        let command: Vec<&str> = children
            .command
            .iter()
            .map(|(p, _)| p.block.as_str())
            .collect();
        let home = children.home(anchor);
        let right: Vec<&str> = children
            .bands
            .iter()
            .chain(&children.r)
            .map(|(p, _)| p.block.as_str())
            .collect();
        let fixed = |block: &str| {
            children
                .bands
                .iter()
                .find(|(p, _)| p.block == block)
                .and_then(|(p, _)| p.rows.zip(fit.tab_rows))
                .map(|(rows, tab)| {
                    f64::from(rows.saturating_add(Self::REX_PANE_ROWS)) / f64::from(tab.max(1))
                })
        };
        let taken: f64 = right.iter().filter_map(|b| fixed(b)).sum();
        let flexible = right.iter().filter(|b| fixed(b).is_none()).count();
        let share_of_rest = (1.0 - taken) / flexible.max(1) as f64;
        let height = |side: &[&str]| {
            side.iter()
                .map(|b| {
                    if taken < 1.0 {
                        fixed(b).unwrap_or(share_of_rest)
                    } else {
                        1.0
                    }
                })
                .sum::<f64>()
        };
        let strip = if top { Dir::Horizontal } else { Dir::Vertical };
        let inside = |set: &[&str], side: &[&str]| side.iter().all(|b| set.contains(b));
        let exactly = |set: &[&str], side: &[&str]| side.len() == set.len() && inside(set, side);
        let weight = |side: &[&str]| {
            side.iter()
                .map(|b| if *b == anchor { home.len() - 1 } else { 1 })
                .sum::<usize>() as f64
        };
        let mut splits = Vec::new();
        tree.splits(&mut splits);
        splits
            .iter()
            .filter_map(|split| {
                let (before, after) = (split.before.as_slice(), split.after.as_slice());
                let leaves = (before.len() + after.len()) as f64;
                let target = match split.dir {
                    _ if split.dir == strip && inside(&l, before) && inside(&l, after) => {
                        Some(before.len() as f64 / leaves)
                    }
                    Dir::Vertical if inside(&home, before) && inside(&home, after) => {
                        Some(weight(before) / (weight(before) + weight(after)))
                    }
                    Dir::Vertical if top && exactly(&l, before) && exactly(&home, after) => {
                        Some(f64::from(children.strip_percent(fit)) / 100.0)
                    }
                    Dir::Vertical if inside(&right, before) && inside(&right, after) => {
                        Some(height(before) / (height(before) + height(after)))
                    }
                    Dir::Vertical if inside(&command, before) && inside(&command, after) => {
                        Some(before.len() as f64 / leaves)
                    }
                    _ => None,
                };
                target
                    .filter(|ratio| (ratio - split.ratio).abs() > Self::TOLERANCE)
                    .map(|ratio| LayoutOp::Resize {
                        before: before[0].to_owned(),
                        after: after[0].to_owned(),
                        dir: split.dir,
                        ratio,
                    })
            })
            .collect()
    }

    /// A band (dashboard pane or Work pane) at the top of the right area (§13.3, Spec §4.3),
    /// below the anchor's last band when it has some. Nothing when a band of `key` is there.
    pub fn plan_band(
        view: &RexView,
        panes: &[Pane],
        anchor: &str,
        key: Option<&str>,
    ) -> Result<Vec<LayoutOp>, PlanError> {
        let tree = view
            .tree_of(anchor)
            .ok_or_else(|| PlanError::AnchorMissing(anchor.to_owned()))?;
        let children = Self::children(tree, panes, anchor);
        if children.bands.iter().any(|(p, _)| p.key.as_deref() == key) {
            return Ok(Vec::new());
        }
        if let Some((last, _)) = children.bands.last() {
            return Ok(vec![LayoutOp::Split {
                target: last.block.clone(),
                side: Side::Below,
                ratio: 50,
            }]);
        }
        let blocks: Vec<&str> = children.r.iter().map(|(p, _)| p.block.as_str()).collect();
        let ops = match blocks.as_slice() {
            [] => Self::plan_right_area(
                tree,
                &children,
                anchor,
                &[Column::L, Column::Command],
                f64::from(Self::BAND_PERCENT) / 100.0,
            ),
            [only] => vec![LayoutOp::Split {
                target: (*only).to_owned(),
                side: Side::Above,
                ratio: 50,
            }],
            [first, ..] => vec![match tree.split_holding(&blocks) {
                Some(split) => LayoutOp::NewSplit {
                    anchor: split.to_owned(),
                    dir: Dir::Vertical,
                    side: Place::Before,
                    ratio: None,
                },
                None => LayoutOp::Split {
                    target: (*first).to_owned(),
                    side: Side::Above,
                    ratio: 50,
                },
            }],
        };
        Ok(ops)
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
