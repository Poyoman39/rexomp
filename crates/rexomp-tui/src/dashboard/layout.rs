use ratatui::layout::Rect;
use rexomp_domain::expr::Value as ExprValue;

use super::scope::Screen;
use super::{Built, Dashboard};
use crate::def::{Definitions, Node, Size};

impl Dashboard {
    /// Lays the node out in `area`: rows split widths, columns share heights by budget.
    pub(super) fn place(&self, node: &Node, area: Rect, now: u64, out: &mut Vec<(Built, Rect)>) {
        match node {
            Node::Panel(id) => {
                if let Some(mut built) = self.build(id, area.width, now)
                    && !built.hidden
                {
                    built.last = true;
                    out.push((built, area));
                }
            }
            Node::Row { row, .. } => {
                let widths = self.widths(row, area.width, now);
                // Boxes sit side by side; rules need a blank column between them.
                let gap = u16::from(!self.framed());
                let mut x = area.x;
                for (child, width) in row.iter().zip(widths) {
                    if width == 0 {
                        continue;
                    }
                    self.place(child, Rect::new(x, area.y, width, area.height), now, out);
                    // One blank column between columns.
                    x += width + gap;
                }
            }
            Node::Col { col, .. } => {
                let built: Vec<Option<Built>> = col
                    .iter()
                    .map(|child| match child {
                        Node::Panel(id) => self.build(id, area.width, now).filter(|b| !b.hidden),
                        _ => None,
                    })
                    .collect();
                let mut built = built;
                let rule = |b: &Built| !b.frame && !b.bare;
                let mut above = false;
                for b in built.iter_mut().flatten() {
                    b.gap = u16::from(above && rule(b));
                    above = rule(b);
                }
                let ends_with_bar =
                    |b: &Built| b.bare && !b.buttons.is_empty() && b.footer.is_none();
                let is_bar = |b: &Built| {
                    ends_with_bar(b)
                        && b.rows.is_empty()
                        && b.header.is_none()
                        && b.labels.is_none()
                };
                let lifts: Vec<bool> = col
                    .iter()
                    .zip(&built)
                    .scan(false, |above, (child, b)| match (child, b) {
                        (_, Some(b)) => {
                            let lift = *above && is_bar(b);
                            *above = ends_with_bar(b);
                            Some(lift)
                        }
                        (Node::Panel(_), None) => Some(false),
                        _ => {
                            *above = false;
                            Some(false)
                        }
                    })
                    .collect();
                let mut built: Vec<Option<Built>> = built
                    .into_iter()
                    .zip(lifts)
                    .map(|(b, lift)| {
                        b.map(|b| {
                            if lift {
                                Built {
                                    lift: true,
                                    button_height: b.button_height.saturating_sub(1),
                                    ..b
                                }
                            } else {
                                b
                            }
                        })
                    })
                    .collect();
                let heights = Self::heights(&built, area.height);
                let last = (0..col.len()).rev().find(|i| heights[*i] > 0);
                if let Some(Some(b)) = last.and_then(|i| built.get_mut(i)) {
                    b.last = true;
                }
                let mut y = area.y;
                for ((child, built), height) in col.iter().zip(built).zip(heights) {
                    if height == 0 {
                        continue;
                    }
                    let rect = Rect::new(area.x, y, area.width, height);
                    match (child, built) {
                        (Node::Panel(_), Some(built)) => out.push((built, rect)),
                        (Node::Panel(_), None) => {}
                        (nested, _) => self.place(nested, rect, now, out),
                    }
                    y += height;
                }
            }
        }
    }

    /// Column widths of a row: fixed and percentage sizes first, `fill` shares the rest.
    fn widths(&self, children: &[Node], width: u16, now: u64) -> Vec<u16> {
        let gaps = if self.framed() {
            0
        } else {
            children.len().saturating_sub(1) as u16
        };
        let avail = width.saturating_sub(gaps);
        // `need` only feeds `fit`: no throwaway build without one.
        let fits = children
            .iter()
            .any(|child| matches!(Self::size(child), Some(Size::Pct { fit: Some(_), .. })));
        let need = if fits {
            children
                .iter()
                .filter(|child| matches!(Self::size(child), None | Some(Size::Fill(_))))
                .map(|child| self.need(child, now))
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        let mut widths: Vec<Option<u16>> = children
            .iter()
            .map(|child| match Self::size(child) {
                Some(Size::Columns(n)) => Some((*n).min(avail)),
                Some(Size::Pct { pct, min, max, fit }) => {
                    let mut w = u32::from(avail) * u32::from(*pct) / 100;
                    if let Some(fit) = fit
                        && let Some(ExprValue::Num(cap)) = self.expr(fit).map(|expr| {
                            expr.eval(&Screen {
                                width,
                                height: 0,
                                need,
                            })
                        })
                    {
                        w = w.min(cap.max(0.0) as u32);
                    }
                    let w = w as u16;
                    Some(
                        w.clamp(
                            min.unwrap_or(0),
                            max.unwrap_or(u16::MAX).max(min.unwrap_or(0)),
                        )
                        .min(avail),
                    )
                }
                _ => None,
            })
            .collect();
        let fixed: u16 = widths.iter().flatten().sum();
        let fills = widths.iter().filter(|w| w.is_none()).count() as u16;
        let rest = avail.saturating_sub(fixed);
        let mut first = true;
        for w in widths.iter_mut().filter(|w| w.is_none()) {
            let share = rest / fills.max(1) + if first { rest % fills.max(1) } else { 0 };
            first = false;
            *w = Some(share);
        }
        widths.into_iter().map(Option::unwrap_or_default).collect()
    }

    fn size(node: &Node) -> Option<&Size> {
        match node {
            Node::Row { size, .. } | Node::Col { size, .. } => size.as_ref(),
            Node::Panel(_) => None,
        }
    }

    /// The width that shows every row of the node's panels whole.
    fn need(&self, node: &Node, now: u64) -> u16 {
        let mut ids = Vec::new();
        Definitions::panel_ids(node, &mut ids);
        ids.iter()
            .filter_map(|id| self.build_at(id, u16::MAX / 2, now, false, true))
            .map(|built| {
                let rows = if built.need > 0 {
                    built.need
                } else {
                    built
                        .rows
                        .iter()
                        .map(|row| row.line.width())
                        .max()
                        .unwrap_or(0) as u16
                };
                rows + 3 * u16::from(built.number) + 2 * u16::from(built.frame)
            })
            .max()
            .unwrap_or(0)
    }

    /// Heights in a column: minimums by priority first, then the rest up to each panel's want.
    fn heights(built: &[Option<Built>], height: u16) -> Vec<u16> {
        let mut out = vec![0u16; built.len()];
        let mut order: Vec<usize> = (0..built.len()).filter(|i| built[*i].is_some()).collect();
        order.sort_by_key(|i| std::cmp::Reverse(built[*i].as_ref().map_or(0, |b| b.priority)));
        let mut left = height;
        for &i in &order {
            let Some(b) = &built[i] else { continue };
            let min = (b.min.max(b.chrome() + 1) + b.gap).min(b.want());
            if min <= left {
                out[i] = min;
                left -= min;
            }
        }
        for &i in &order {
            let Some(b) = &built[i] else { continue };
            if out[i] == 0 {
                continue;
            }
            let more = b.want().saturating_sub(out[i]).min(left);
            out[i] += more;
            left -= more;
        }
        out
    }
}
