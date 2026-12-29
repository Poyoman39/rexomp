use std::collections::HashMap;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use unicode_width::UnicodeWidthChar;

use super::scope::PanelVars;
use super::{Bound, Built, Dashboard, FILTER_FIELD_WIDTH, Hit, Request, covers};
use crate::button::{self, Compact, Face, Look, Size, State};
use crate::data::{Record, SourceData};
use crate::def::{Header, Node, Segments};
use crate::format::Template;
use crate::text::{self, Line, fit};
use crate::theme::{BUTTON_KINDS, Theme};

impl Dashboard {
    /// Draws the whole view into `area` and remembers what each key and click does.
    pub fn render(&mut self, area: Rect, buf: &mut Buffer, now: u64) {
        self.bindings.clear();
        self.hits.clear();
        self.bar_buttons.clear();
        self.lists.clear();
        self.wheel_focus = self.wheel_focus.filter(|&at| self.row_focus == Some(at));
        self.menus.clear();
        self.focusable.clear();
        self.inert.clear();
        if area.width == 0 || area.height == 0 {
            return;
        }
        self.selectable.clear();
        let body = self.draw_header_and_footer(area, buf, now);
        let keys: Vec<(String, Bound)> = self
            .def
            .views
            .get(&self.view)
            .map(|view| {
                let none = SourceData::default();
                view.keys
                    .iter()
                    .filter_map(|(key, spec)| {
                        self.bind(spec, None, &none, None, now)
                            .map(|bound| (key.clone(), bound))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.bindings.extend(keys);
        let placed = self.settle_bars(
            |dash| {
                let mut placed: Vec<(Built, Rect)> = Vec::new();
                if let Some(root) = dash.root(area.width, area.height) {
                    dash.place(root, body, now, &mut placed);
                }
                placed
            },
            |(built, _)| built,
        );
        let mut number = 0usize;
        let mut lettered = HashMap::new();
        let placed: Vec<(Built, Rect)> = placed
            .into_iter()
            .enumerate()
            .map(|(index, (built, rect))| {
                let border = built.border.or_else(|| Some(Theme::panel_border(index)));
                (Built { border, ..built }, rect)
            })
            .collect();
        if self.is_small() {
            self.follow_row(&placed);
        }
        for (built, rect) in &placed {
            self.draw_panel(built, *rect, buf, &mut number, &mut lettered, now);
        }
        self.draw_overlay(area, buf, now);
    }

    /// Keeps the selection on the row with the same `id` when new data moves it.
    fn follow_row(&mut self, placed: &[(Built, Rect)]) {
        let ids = placed
            .iter()
            .flat_map(|(built, _)| &built.rows)
            .filter(|row| row.bound.is_some())
            .map(|row| {
                let at = row.record.as_ref()?;
                let item = self.data.get(&*at.source)?.items.get(at.index)?;
                item.get("id").cloned()
            })
            .collect();
        let before = std::mem::replace(&mut self.row_ids, ids);
        let moved = self
            .row_focus
            .and_then(|at| before.get(at)?.as_ref())
            .and_then(|id| self.row_ids.iter().position(|row| row.as_ref() == Some(id)))
            .filter(|&at| self.row_focus != Some(at));
        if moved.is_some() {
            self.row_focus = moved;
            self.wheel_focus = self.wheel_focus.and(moved);
            self.last_click = None;
        }
    }

    fn draw_header_and_footer(&mut self, area: Rect, buf: &mut Buffer, now: u64) -> Rect {
        let header = self.header(now);
        let top = u16::from(header.is_some());
        if let Some((left, right)) = header {
            let rw = u16::try_from(right.width())
                .unwrap_or(u16::MAX)
                .min(area.width);
            let rx = area.x + area.width - rw;
            right.draw(buf, rx, area.y, rw, Style::default());
            if let Some((badge, _)) = right
                .spans
                .first()
                .filter(|_| self.newer_install.is_some() && self.is_overview())
            {
                let x = rx.saturating_add(u16::try_from(text::width(badge)).unwrap_or(u16::MAX));
                let (look, width) = self.get_restart_look();
                let button = Rect::new(x.saturating_add(1), area.y, width, 1).intersection(area);
                self.draw_restart(button, look, buf);
            }
            left.draw(
                buf,
                area.x,
                area.y,
                area.width.saturating_sub(rw + u16::from(rw > 0)),
                Style::default(),
            );
        }
        let footer = self.footer(now);
        let body = Rect::new(
            area.x,
            area.y + top,
            area.width,
            area.height
                .saturating_sub(top + u16::from(footer.is_some())),
        );
        if let Some(footer) = footer {
            footer.draw(
                buf,
                area.x,
                area.y + area.height - 1,
                area.width,
                Style::default(),
            );
        }
        body
    }

    fn get_restart_look(&self) -> (Look, u16) {
        let look = Look {
            compact: Compact::Always,
            ..self.get_look()
        };
        let width = button::place(
            Rect::new(0, 0, u16::MAX, 1),
            look,
            &[Self::get_restart_face()],
        )[0]
        .map_or(0, |rect| rect.width);
        (look, width)
    }

    fn get_restart_face() -> Face<'static> {
        Face {
            key: "u",
            label: "Restart",
            kind: Theme::button_kind("start").unwrap_or(BUTTON_KINDS[0].1),
        }
    }

    fn draw_restart(&mut self, area: Rect, look: Look, buf: &mut Buffer) {
        let state = State {
            hover: !self.covered() && covers(area, self.hover),
            pressed: covers(area, self.pressed),
            ..State::default()
        };
        let face = Self::get_restart_face();
        button::paint(
            buf,
            area,
            &face,
            look,
            Size::Compact,
            state,
            self.images.as_mut(),
        );
        let bound = Bound {
            request: Request::Run {
                argv: vec!["rexomp".to_owned(), "restart".to_owned()],
                pane: false,
                zoom: false,
                label: None,
            },
            confirm: None,
        };
        self.bindings.insert(face.key.to_owned(), bound.clone());
        self.hits.push(Hit {
            area,
            bound,
            row: None,
        });
    }

    fn draw_overlay(&mut self, area: Rect, buf: &mut Buffer, now: u64) {
        if let Some(confirm) = &self.confirm {
            self.choices = Self::draw_confirm(
                &confirm.question,
                self.get_look(),
                self.hover,
                area,
                buf,
                self.images.as_mut(),
            );
        } else if let Some(dropdown) = self.dropdown.as_mut() {
            let data = self.data.get(dropdown.source());
            dropdown.draw(data, area, self.look.icons, buf);
        } else if self.help {
            let keys: Vec<String> = {
                let mut keys: Vec<&String> = self.bindings.keys().collect();
                keys.sort();
                keys.into_iter().map(|k| k.to_string()).collect()
            };
            let keys = format!("keys: {}", keys.join(" "));
            Self::modal(
                &[keys.as_str(), "e edit the dashboard · ? close"],
                area,
                buf,
            );
        } else if let Some((toast, _)) = self.toast.as_ref().filter(|(_, until)| now < *until) {
            let mut line = Line::new();
            line.push(
                format!(" {toast} "),
                Style::default().fg(Color::Black).bg(Color::Yellow),
            );
            let y = area.y + area.height - 1;
            line.draw(buf, area.x, y, area.width, Style::default());
        }
    }

    fn is_overview(&self) -> bool {
        self.view == "master" && matches!(self.solo, Some(Node::Col { .. }))
    }

    /// The view's header line: left (title style by default) and right (dim), with the corner
    /// warning first on the right; none when the view defines no header and nothing is wrong.
    /// Isolated panels draw only the warning.
    fn header(&self, now: u64) -> Option<(Line, Line)> {
        let none = Header::default();
        let view = self
            .def
            .views
            .get(&self.view)
            .filter(|_| self.solo.is_none())
            .map_or(&none, |view| &view.header);
        let badge = self.badge.as_ref().or(self.warning.as_ref());
        let defined = [&view.left, &view.right]
            .into_iter()
            .flat_map(Segments::parts)
            .any(|(text, _)| !text.is_empty());
        if !defined && badge.is_none() {
            return None;
        }
        let vars = self.vars(None, None, now, 0);
        let left = Self::segments(&view.left, &vars, Theme::title());
        let mut right = Line::new();
        if let Some(version) = &self.newer_install {
            right.push(format!("⚠ config needs rexomp v{version}"), Theme::warn());
            let gap = if self.is_overview() {
                usize::from(self.get_restart_look().1) + 3
            } else {
                2
            };
            right.push(" ".repeat(gap), Style::default());
        } else if let Some(badge) = badge {
            right.push(format!("⚠ {badge}  "), Theme::warn());
        }
        right
            .spans
            .extend(Self::segments(&view.right, &vars, Theme::dim()).spans);
        Some((left, right))
    }

    /// The view's last line, when it has one; typing a filter shows how to end it instead.
    fn footer(&self, now: u64) -> Option<Line> {
        let view = self
            .def
            .views
            .get(&self.view)
            .filter(|_| self.solo.is_none())?;
        let footer = view.footer.as_ref()?;
        if self.typing {
            let mut line = Line::new();
            line.push(
                format!("type to filter: {}▏ · ⏎ keep · Esc clear", self.filter),
                Theme::dim(),
            );
            return Some(line);
        }
        Some(Self::segments(
            footer,
            &self.vars(None, None, now, 0),
            Theme::dim(),
        ))
    }

    pub(super) fn get_filter_field(&self) -> Option<String> {
        (self.typing || !self.filter.is_empty()).then(|| {
            let cursor = if self.typing { "▏" } else { "" };
            let room = FILTER_FIELD_WIDTH.saturating_sub(text::width(cursor));
            let tail: Vec<char> = self
                .filter
                .chars()
                .rev()
                .scan(0, |used, c| {
                    *used += UnicodeWidthChar::width(c).unwrap_or(0);
                    (*used <= room).then_some(c)
                })
                .collect();
            let shown: String = tail.into_iter().rev().collect();
            fit(&format!("{shown}{cursor}"), FILTER_FIELD_WIDTH, false)
        })
    }

    /// A style of the definition's `[styles]`.
    pub(super) fn named_style(&self, name: &str) -> Style {
        self.def
            .styles
            .get(name)
            .map_or_else(Style::default, |spec| Theme::get(spec))
    }

    fn segments(segments: &Segments, vars: &PanelVars<'_>, default: Style) -> Line {
        let mut line = Line::new();
        for (text, style) in segments.parts() {
            let text = Template::render(text, vars);
            if !text.is_empty() {
                line.push(
                    text,
                    style.map_or(default, |rule| Self::cell_style(Some(rule), &Record::new())),
                );
            }
        }
        line
    }

    /// What the keys of the focused zone do (`{keys}` in a view's footer).
    fn zone_keys(&self) -> &'static str {
        if self.in_rows {
            "↑↓ move · ⏎ open · Tab next"
        } else {
            "←→ choose · ⏎ press · Tab next"
        }
    }

    pub(super) fn vars<'a>(
        &'a self,
        panel: Option<&'a SourceData>,
        row: Option<&'a Record>,
        now: u64,
        width: u16,
    ) -> PanelVars<'a> {
        PanelVars {
            all: &self.data,
            panel,
            row,
            project: &self.project,
            now,
            width,
            hidden: 0,
            filter: &self.filter,
            keys: self.zone_keys(),
        }
    }
}
