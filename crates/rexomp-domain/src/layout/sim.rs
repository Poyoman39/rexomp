//! An in-memory Rex window that applies layout ops the way Rex does (§13.6), for the planner's
//! property tests and the client's fake Rex port.

use super::{Dir, LayoutOp, Node, Place, Rect, RexView, ViewWindow};
use crate::ports::Side;

#[derive(Clone, Debug)]
pub struct Sim {
    pub session_id: String,
    pub window_id: String,
    pub revision: u64,
    tree: Option<Node>,
    next: u32,
}

impl Sim {
    /// A window holding the one block `first`; new ids are prefixed by the window's.
    pub fn new(session_id: &str, window_id: &str, first: &str) -> Sim {
        Sim {
            session_id: session_id.to_owned(),
            window_id: window_id.to_owned(),
            revision: 1,
            tree: Some(Node::Leaf {
                block: first.to_owned(),
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 1.0,
                    h: 1.0,
                },
            }),
            next: 0,
        }
    }

    pub fn view(&self) -> RexView {
        let blocks = self
            .tree
            .as_ref()
            .map(|tree| tree.leaves().iter().map(|(b, _)| (*b).to_owned()).collect())
            .unwrap_or_default();
        RexView {
            session_id: self.session_id.clone(),
            revision: self.revision,
            windows: vec![ViewWindow {
                window_id: self.window_id.clone(),
                blocks,
                layout: self.tree.clone(),
            }],
        }
    }

    fn id(&mut self, kind: &str) -> String {
        self.next += 1;
        format!("{kind}:{}.{}", self.window_id, self.next)
    }

    fn leaf(block: String) -> Node {
        Node::Leaf {
            block,
            rect: Rect::default(),
        }
    }

    /// Applies a placement or resize op; returns the new block of a placement.
    pub fn apply(&mut self, op: &LayoutOp) -> Result<Option<String>, String> {
        let result = match op {
            LayoutOp::Split {
                target,
                side,
                ratio,
            } => self.split(target, *side, *ratio).map(Some),
            LayoutOp::NewSplit {
                anchor,
                dir,
                side,
                ratio,
            } => self
                .new_split(anchor, *dir, *side, ratio.unwrap_or(0.5))
                .map(Some),
            LayoutOp::Resize {
                before,
                after,
                dir,
                ratio,
            } => self.resize(before, after, *dir, *ratio).map(|()| None),
            LayoutOp::Handoff { .. } | LayoutOp::Noop { .. } | LayoutOp::Keep { .. } => Ok(None),
        };
        self.relayout();
        result
    }

    pub fn split(&mut self, target: &str, side: Side, pct: u8) -> Result<String, String> {
        let block = self.id("block");
        let split = self.id("split");
        let share = f64::from(pct) / 100.0;
        let new = Self::leaf(block.clone());
        let tree = self.tree.take().ok_or("empty window")?;
        let (tree, done) = Self::replace(tree, &|node| match node {
            Node::Leaf { block: leaf, .. } if leaf == target => {
                let (dir, ratio, new_first) = match side {
                    Side::Right => (Dir::Horizontal, 1.0 - share, false),
                    Side::Left => (Dir::Horizontal, share, true),
                    Side::Below => (Dir::Vertical, 1.0 - share, false),
                    Side::Above => (Dir::Vertical, share, true),
                };
                let (before, after) = if new_first {
                    (new.clone(), node.clone())
                } else {
                    (node.clone(), new.clone())
                };
                Some(Node::Split {
                    id: split.clone(),
                    dir,
                    ratio,
                    before: Box::new(before),
                    after: Box::new(after),
                })
            }
            _ => None,
        });
        self.tree = Some(tree);
        if !done {
            return Err(format!("block target {target:?} not found"));
        }
        self.revision += 1;
        self.relayout();
        Ok(block)
    }

    pub fn new_split(
        &mut self,
        anchor: &str,
        dir: Dir,
        side: Place,
        ratio: f64,
    ) -> Result<String, String> {
        let block = self.id("block");
        self.place(&block, anchor, dir, side, ratio)?;
        Ok(block)
    }

    /// Puts the existing `block` in a new split beside `anchor`, as `session.move_block` does.
    pub fn place(
        &mut self,
        block: &str,
        anchor: &str,
        dir: Dir,
        side: Place,
        ratio: f64,
    ) -> Result<(), String> {
        let split = self.id("split");
        let new = Self::leaf(block.to_owned());
        let tree = self.tree.take().ok_or("empty window")?;
        let (tree, done) = Self::replace(tree, &|node| {
            let hit = match node {
                Node::Split { id, .. } => id == anchor,
                Node::Leaf { block, .. } => block == anchor,
            };
            hit.then(|| {
                let (before, after) = match side {
                    Place::Before => (new.clone(), node.clone()),
                    Place::After => (node.clone(), new.clone()),
                };
                Node::Split {
                    id: split.clone(),
                    dir,
                    ratio,
                    before: Box::new(before),
                    after: Box::new(after),
                }
            })
        });
        self.tree = Some(tree);
        if !done {
            return Err(format!("anchor {anchor:?} not found"));
        }
        self.revision += 1;
        self.relayout();
        Ok(())
    }

    /// Sets the ratio of the lowest split of direction `dir` with `before` before and `after`
    /// after it.
    pub fn resize(
        &mut self,
        before: &str,
        after: &str,
        dir: Dir,
        ratio: f64,
    ) -> Result<(), String> {
        fn walk(node: &mut Node, b: &str, a: &str, want: Dir, value: f64) -> bool {
            let Node::Split {
                dir,
                ratio,
                before,
                after,
                ..
            } = node
            else {
                return false;
            };
            if walk(before, b, a, want, value) || walk(after, b, a, want, value) {
                return true;
            }
            if *dir == want && before.contains(b) && after.contains(a) {
                *ratio = value;
                return true;
            }
            false
        }
        let tree = self.tree.as_mut().ok_or("empty window")?;
        if !walk(tree, before, after, dir, ratio) {
            return Err(format!(
                "no {} border between {before} and {after}",
                dir.as_str()
            ));
        }
        self.revision += 1;
        self.relayout();
        Ok(())
    }

    /// Closes `block`; its sibling takes the split's space, as in Rex.
    pub fn close(&mut self, block: &str) -> Result<(), String> {
        fn remove(node: Node, target: &str) -> (Option<Node>, bool) {
            match node {
                Node::Leaf { block, .. } if block == target => (None, true),
                leaf @ Node::Leaf { .. } => (Some(leaf), false),
                Node::Split {
                    id,
                    dir,
                    ratio,
                    before,
                    after,
                } => {
                    let (before, hit_before) = remove(*before, target);
                    let (after, hit_after) = remove(*after, target);
                    let node = match (before, after) {
                        (Some(before), Some(after)) => Some(Node::Split {
                            id,
                            dir,
                            ratio,
                            before: Box::new(before),
                            after: Box::new(after),
                        }),
                        (one, None) | (None, one) => one,
                    };
                    (node, hit_before || hit_after)
                }
            }
        }
        let tree = self.tree.take().ok_or("empty window")?;
        let (tree, hit) = remove(tree, block);
        self.tree = tree;
        if !hit {
            return Err(format!("no block {block}"));
        }
        self.revision += 1;
        self.relayout();
        Ok(())
    }

    fn replace(node: Node, at: &dyn Fn(&Node) -> Option<Node>) -> (Node, bool) {
        if let Some(new) = at(&node) {
            return (new, true);
        }
        match node {
            Node::Split {
                id,
                dir,
                ratio,
                before,
                after,
            } => {
                let (before, hit) = Self::replace(*before, at);
                let (after, hit_after) = if hit {
                    (*after, false)
                } else {
                    Self::replace(*after, at)
                };
                (
                    Node::Split {
                        id,
                        dir,
                        ratio,
                        before: Box::new(before),
                        after: Box::new(after),
                    },
                    hit || hit_after,
                )
            }
            leaf => (leaf, false),
        }
    }

    fn relayout(&mut self) {
        fn place(node: &mut Node, area: Rect) {
            match node {
                Node::Leaf { rect, .. } => *rect = area,
                Node::Split {
                    dir,
                    ratio,
                    before,
                    after,
                    ..
                } => {
                    let (first, second) = match dir {
                        Dir::Horizontal => {
                            let w = area.w * *ratio;
                            (
                                Rect { w, ..area },
                                Rect {
                                    x: area.x + w,
                                    w: area.w - w,
                                    ..area
                                },
                            )
                        }
                        Dir::Vertical => {
                            let h = area.h * *ratio;
                            (
                                Rect { h, ..area },
                                Rect {
                                    y: area.y + h,
                                    h: area.h - h,
                                    ..area
                                },
                            )
                        }
                    };
                    place(before, first);
                    place(after, second);
                }
            }
        }
        if let Some(tree) = self.tree.as_mut() {
            place(
                tree,
                Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 1.0,
                    h: 1.0,
                },
            );
        }
    }
}
