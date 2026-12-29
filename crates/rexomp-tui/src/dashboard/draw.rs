use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Flex, Layout, Offset, Rect};
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Widget, Wrap};

use super::{
    Built, BuiltButton, BuiltCard, BuiltIcon, CardLayout, Dashboard, Hit, Press, Request, Row,
    RowRef, Shown, TitleButton, covers, fill_overflow, filled, get_bounds, get_section_offset,
    get_title_chips, get_title_hits, get_window, to_title_line, wrap,
};
use crate::button::images::Images;
use crate::button::{self, Compact, Face, Look, State};
use crate::data::{Record, SourceData};
use crate::def::{ActionSpec, Button};
use crate::dropdown::Dropdown;
use crate::format::Template;
use crate::text::{self, Line, fit};
use crate::theme::Theme;

impl Dashboard {
    fn window_sections<'r>(
        &mut self,
        rows: &'r [Row],
        target: Option<usize>,
        indent: &str,
    ) -> Vec<Shown<'r>> {
        let groups = rows
            .chunk_by(|a, b| a.window == b.window)
            .scan(0, |start, group| {
                let at = *start;
                *start += group.len();
                Some((at, group))
            });
        groups
            .flat_map(|(start, group)| {
                let unfolded =
                    |rows: &'r [Row]| rows.iter().map(|row| (Cow::Borrowed(row), &[][..]));
                let Some(window) = group[0].window.clone() else {
                    return unfolded(group).collect::<Vec<_>>();
                };
                let kept = self.scroll.get(&window.id).copied().unwrap_or(0);
                let index = target
                    .and_then(|target| target.checked_sub(start))
                    .filter(|&index| index < group.len());
                let (offset, show) = if group.len() <= window.cap {
                    (0, group.len())
                } else {
                    let offset = get_section_offset(group.len(), window.cap, kept, index);
                    (offset, window.cap)
                };
                self.scroll.insert(window.id.clone(), offset);
                let marker = |folded: &'r [Row]| {
                    let mut line = Line::new();
                    line.push(
                        format!("{indent}{}", fill_overflow(&window.overflow, folded.len())),
                        Theme::dim(),
                    );
                    let row = Row {
                        window: Some(window.clone()),
                        ..Row::heading(line)
                    };
                    (Cow::Owned(row), folded)
                };
                let (above, rest) = group.split_at(offset);
                let (shown, below) = rest.split_at(show);
                (!above.is_empty())
                    .then(|| marker(above))
                    .into_iter()
                    .chain(unfolded(shown))
                    .chain((!below.is_empty()).then(|| marker(below)))
                    .collect()
            })
            .collect()
    }

    pub(super) fn draw_panel(
        &mut self,
        built: &Built,
        rect: Rect,
        buf: &mut Buffer,
        number: &mut usize,
        lettered: &mut HashMap<char, usize>,
        now: u64,
    ) {
        let (mut x, mut w) = (rect.x, rect.width);
        let mut y = rect.y + built.gap;
        let mut bottom = rect.y + rect.height;
        let mut footer = built.footer.as_ref();
        if built.frame && rect.height >= 2 && rect.width >= 4 {
            let hits = self.frame(built, rect, buf);
            self.hits.extend(hits);
            (x, w, bottom, footer) = (x + 1, w - 2, bottom - 1, None);
            y += 1;
        } else if !built.bare {
            let inset = u16::from(self.is_small()).min(w);
            let (x, w) = (x + inset, w - inset);
            built.title.draw(buf, x, y, w, Style::default());
            self.paint_chips(
                &get_title_chips(&built.title_parts, &built.title, x, y, w),
                buf,
            );
            self.hits
                .extend(get_title_hits(&built.title_parts, &built.title, x, y, w));
            y += 1;
        }
        if let Some(header) = &built.header
            && y < bottom
        {
            header.draw(buf, x, y, w, Style::default());
            y += 1;
        }
        let cards = Self::get_card_layout(built, bottom.saturating_sub(y));
        if let Some(labels) = &built.labels
            && y < bottom
            && cards.is_none()
        {
            labels.draw(buf, x, y, w, Self::labels_style());
            y += 1;
        }
        let indent = "   ";
        let still = self.wheel_focus.is_some();
        let first = self.selectable.len();
        let focus = self.row_focus.and_then(|focus| focus.checked_sub(first));
        let target = focus
            .and_then(|n| {
                built
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| row.bound.is_some())
                    .nth(n)
            })
            .map(|(index, _)| index);
        let rows = self.window_sections(&built.rows, target.filter(|_| !still), indent);
        let overflowing: HashSet<&str> = rows
            .iter()
            .filter(|(_, folded)| !folded.is_empty())
            .filter_map(|(row, _)| row.window.as_ref())
            .map(|window| window.id.as_str())
            .collect();
        let target = focus.and_then(|n| {
            rows.iter()
                .enumerate()
                .flat_map(|(index, shown)| get_bounds(shown).map(move |_| index))
                .nth(n)
        });
        let focused = target
            .and_then(|index| rows.get(index))
            .and_then(|(row, _)| row.record.as_ref());
        let mut buttons = self.bind_bar_buttons(built, focused, now);
        let small = self.is_small();
        if small {
            self.keep_one_line(&mut buttons, built.look, w);
        }
        let footer_height = u16::from(footer.is_some());
        let overflows =
            built.button_height > bottom.saturating_sub(y).saturating_sub(footer_height);
        let size = if !buttons.is_empty()
            && (built.narrow
                || (!small
                    && self.look.compact == Compact::Auto
                    && built.look.compact == Compact::Always
                    && overflows))
        {
            button::Size::Icon
        } else {
            button::get_bar_size(
                button::get_bar_area(Rect::new(x, y, w, bottom.saturating_sub(y))),
                built.look,
                &buttons.iter().map(BuiltButton::face).collect::<Vec<_>>(),
            )
        };
        let tail = footer_height
            + if size == button::Size::Icon {
                button::get_icon_bar_height(w, buttons.len())
                    .saturating_sub(u16::from(built.flush) + u16::from(built.lift))
            } else {
                built.button_height
            };
        let room = bottom.saturating_sub(y).saturating_sub(tail);
        self.lists
            .push((Rect::new(x, y, w, room), built.id.clone()));
        if rows.is_empty() && built.buttons.is_empty() && room > 0 && !built.empty.is_empty() {
            let shown = built.empty.len().min(usize::from(room));
            for text in built.empty[..shown - 1]
                .iter()
                .cloned()
                .chain(std::iter::once(built.empty[shown - 1..].join(" ")))
            {
                Line::new()
                    .push(format!("{indent}{text}"), Theme::dim())
                    .draw(buf, x, y, w, Style::default());
                y += 1;
            }
        }
        let kept = self.scroll.get(&built.id).copied().unwrap_or(0);
        let (offset, show) = get_window(
            rows.len(),
            usize::from(room),
            kept,
            target.filter(|_| !still),
        );
        self.scroll.insert(built.id.clone(), offset);
        let count = |rows: &[Shown<'_>]| rows.iter().filter(|(row, _)| !row.rule).count();
        let marker = |hidden: usize| {
            let mut line = Line::new();
            let text = fill_overflow(&built.overflow, hidden);
            line.push(format!("{indent}{text}"), Theme::dim());
            line
        };
        if offset > 0 && y < bottom.saturating_sub(tail) {
            let line = match count(&rows[..offset]) {
                // Only a group's rule is above: it takes the line itself.
                0 => rows[0].0.line.clone(),
                hidden => marker(hidden),
            };
            line.draw(buf, x, y, w, Style::default());
            y += 1;
        }
        self.selectable
            .extend(rows[..offset].iter().flat_map(get_bounds).cloned());
        y += cards.map_or(0, |cards| cards.top);
        for (row, folded) in rows.iter().skip(offset).take(show) {
            if let Some(window) = row
                .window
                .as_ref()
                .filter(|window| overflowing.contains(window.id.as_str()))
            {
                self.lists.push((Rect::new(x, y, w, 1), window.id.clone()));
            }
            self.selectable
                .extend(folded.iter().filter_map(|row| row.bound.clone()));
            if let (Some(cards), Some(card)) = (cards, &row.card) {
                self.draw_card(row, card, Rect::new(x, y, w, BuiltCard::HEIGHT), buf);
                y += BuiltCard::HEIGHT + cards.gap;
                continue;
            }
            self.draw_row(built, row, Rect::new(x, y, w, 1), buf, number, lettered);
            y += 1 + cards.map_or(0, |cards| cards.gap);
        }
        self.selectable
            .extend(rows[offset + show..].iter().flat_map(get_bounds).cloned());
        if offset + show < rows.len() && y < bottom.saturating_sub(tail) {
            marker(count(&rows[offset + show..])).draw(buf, x, y, w, Style::default());
        }
        let inner = Rect {
            x,
            y: rect.y,
            width: w,
            height: bottom - rect.y,
        };
        self.draw_buttons(built, &buttons, size, footer, inner, buf);
        self.bindings.extend(built.keys.iter().cloned());
    }

    /// The cards and the rules of their groups in `height`, with an empty line above, between and
    /// below them. Those go when there is no room for them: the last one, the first one, then the
    /// others. `None` when they do not all fit, or another row has no card.
    fn get_card_layout(built: &Built, height: u16) -> Option<CardLayout> {
        let gaps = u16::try_from(built.rows.len()).ok()?.checked_sub(1)?;
        let rules = u16::try_from(built.rows.iter().filter(|row| row.rule).count()).ok()?;
        let lines = (gaps + 1 - rules)
            .saturating_mul(BuiltCard::HEIGHT)
            .saturating_add(rules);
        let room = height.checked_sub(u16::from(built.footer.is_some()) + built.button_height)?;
        let has_cards = built.rows.iter().all(|row| row.card.is_some() || row.rule);
        [(1, 1, 1), (1, 1, 0), (0, 1, 0), (0, 0, 0)]
            .into_iter()
            .filter(|_| has_cards)
            .find(|(top, gap, below)| {
                let empty = gaps.saturating_mul(*gap).saturating_add(top + below);
                lines.saturating_add(empty) <= room
            })
            .map(|(top, gap, _)| CardLayout { top, gap })
    }

    fn draw_card(&mut self, row: &Row, card: &BuiltCard, area: Rect, buf: &mut Buffer) {
        let width = area.width - BuiltCard::TEXT - 1;
        for (line, y) in card.lines.iter().zip(area.y..) {
            line.draw(buf, area.x + BuiltCard::TEXT, y, width, Style::default());
        }
        if let Some(style) = self.get_row_style(row, area) {
            buf.set_style(area, style);
        }
        let icon = BuiltCard::ICON.offset(Offset::new(area.x.into(), area.y.into()));
        if !self.draw_tile(&card.icon, icon, buf) {
            let known = self.card().and_then(|c| c.symbols.get(&card.icon));
            let (symbol, style) = known.map_or(("•", Theme::dim()), |symbol| {
                let style = Self::cell_style(symbol.style.as_ref(), &Record::new());
                (symbol.text.as_str(), style)
            });
            buf.set_string(icon.x + 1, icon.y, symbol, style);
        }
        self.push_row(row, area);
    }

    /// `false` when `name` has no image to draw.
    fn draw_tile(&mut self, name: &str, area: Rect, buf: &mut Buffer) -> bool {
        let Some(images) = self.images.as_mut().filter(|_| self.look.images) else {
            return false;
        };
        let Some(png) = self.tiles.get(name) else {
            return false;
        };
        let is_drawn = images.draw_tile(buf, area, name, png);
        if !is_drawn {
            self.tiles.remove(name);
        }
        is_drawn
    }

    /// How a row with an action shows that it is selected or under the mouse.
    fn get_row_style(&self, row: &Row, area: Rect) -> Option<Style> {
        row.bound.as_ref()?;
        let name = if self.row_focus == Some(self.selectable.len()) {
            if self.in_rows {
                "selected"
            } else {
                "selected_inactive"
            }
        } else if !self.covered() && covers(area, self.hover) {
            "hovered"
        } else {
            return None;
        };
        Some(self.named_style(name))
    }

    /// Makes the row drawn at `area` the next one to select.
    fn push_row(&mut self, row: &Row, area: Rect) {
        if let Some(bound) = &row.bound {
            self.hits.push(Hit {
                area,
                bound: bound.clone(),
                row: Some(self.selectable.len()),
            });
            self.selectable.push(bound.clone());
        }
    }

    fn draw_row(
        &mut self,
        built: &Built,
        row: &Row,
        area: Rect,
        buf: &mut Buffer,
        number: &mut usize,
        lettered: &mut HashMap<char, usize>,
    ) {
        let (x, y, w) = (area.x, area.y, area.width);
        let mut line = self.row_key_line(built, row, number, lettered);
        line.spans.extend(row.line.spans.iter().cloned());
        let compact = Look {
            compact: Compact::Always,
            ..self.get_look()
        };
        let icons = self.icon_texts(row, compact);
        let gap = u16::from(
            icons
                .first()
                .is_some_and(|(_, _, icon)| icon.label.is_empty()),
        );
        let room = usize::from(w).saturating_sub(
            usize::from(gap)
                + icons
                    .iter()
                    .map(|(glyph, _, _)| text::width(glyph))
                    .sum::<usize>(),
        );
        let mut line = if !icons.is_empty() && line.width() > room {
            line.fit(room, false, Style::default())
        } else {
            line
        };
        let text_end = x.saturating_add(u16::try_from(line.width()).unwrap_or(u16::MAX));
        let icon_areas: Vec<(Rect, &BuiltIcon)> = icons
            .iter()
            .scan(text_end.saturating_add(gap), |at, (glyph, _, icon)| {
                let width = u16::try_from(text::width(glyph)).unwrap_or(u16::MAX);
                let area = if icon.label.is_empty() {
                    Rect::new(*at, y, button::ICON_WIDTH, 1)
                } else {
                    Rect::new(at.saturating_add(1), y, width.saturating_sub(1), 1)
                };
                *at = at.saturating_add(width);
                Some((area, *icon))
            })
            .collect();
        line.push(" ".repeat(usize::from(gap)), Style::default());
        line.spans.extend(
            icons
                .iter()
                .map(|(glyph, style, _)| (glyph.clone(), *style)),
        );
        line.draw(buf, x, y, w, Style::default());
        let covered = self.covered();
        let hovered_icon = icon_areas
            .iter()
            .filter(|(_, icon)| icon.label.is_empty())
            .map(|(area, _)| *area)
            .find(|area| !covered && covers(*area, self.hover));
        let row_area = Rect::new(x, y, w, 1);
        let is_focused = self.row_focus == Some(self.selectable.len());
        if let Some(style) = self
            .get_row_style(row, row_area)
            .filter(|_| is_focused || hovered_icon.is_none())
        {
            buf.set_style(row_area, style);
        }
        let field = self.typing || !self.filter.is_empty();
        icon_areas.iter().for_each(|(area, icon)| {
            if field && !icon.label.is_empty() && icon.bound.request == Request::StartFilter {
                button::draw_field(buf, *area, &icon.face(), compact);
                return;
            }
            let size = if icon.label.is_empty() {
                button::Size::Icon
            } else {
                button::Size::Compact
            };
            let state = State {
                hover: !covered && covers(*area, self.hover),
                pressed: covers(*area, self.pressed),
                ..State::default()
            };
            button::paint(
                buf,
                *area,
                &icon.face(),
                compact,
                size,
                state,
                self.images.as_mut(),
            );
        });
        if row.bound.is_some() && self.row_focus == Some(self.selectable.len()) {
            self.bindings.extend(
                row.icons
                    .iter()
                    .map(|icon| (icon.key.clone(), icon.bound.clone())),
            );
        }
        self.hits.extend(icon_areas.iter().map(|(area, icon)| Hit {
            area: *area,
            bound: icon.bound.clone(),
            row: None,
        }));
        self.push_row(row, row_area);
    }

    fn row_key_line(
        &mut self,
        built: &Built,
        row: &Row,
        number: &mut usize,
        lettered: &mut HashMap<char, usize>,
    ) -> Line {
        let mut line = Line::new();
        let letter = Self::key_letter(&built.row_keys);
        if built.number || letter.is_some() {
            let key = if row.keyed && !row.heading {
                match letter {
                    Some(letter) if row.bound.is_some() => {
                        let n = lettered.entry(letter).or_default();
                        *n += 1;
                        (*n <= 9).then(|| format!("{letter}{n}"))
                    }
                    Some(_) => None,
                    None => {
                        *number += 1;
                        (*number <= 9).then(|| number.to_string())
                    }
                }
            } else {
                None
            };
            match letter {
                // ` d1 ` before a deploy todo, nothing before other lines.
                Some(_) if built.key_width == 0 => {
                    if let Some(key) = &key {
                        line.push(format!(" {key} "), Theme::get("cyan"));
                    }
                }
                Some(_) => {
                    let label = key.as_deref().unwrap_or_default();
                    line.push(format!(" {label:<2} "), Theme::get("cyan"));
                }
                None => {
                    let label = key.clone().unwrap_or_default();
                    line.push(fit(&label, 2, true), Theme::dim())
                        .push(" ", Style::default());
                }
            }
            if let (Some(key), Some(bound)) = (key, &row.bound) {
                self.bindings.insert(key, bound.clone());
            }
        }
        line
    }

    fn paint_chips(&mut self, chips: &[(Rect, &TitleButton)], buf: &mut Buffer) {
        let look = Look {
            compact: Compact::Always,
            ..self.get_look()
        };
        let covered = self.covered();
        chips.iter().for_each(|(area, chip)| {
            let state = State {
                hover: !covered && covers(*area, self.hover),
                pressed: covers(*area, self.pressed),
                ..State::default()
            };
            let face = Face {
                key: &chip.key,
                label: &chip.label,
                kind: chip.kind,
            };
            let size = if chip.label.is_empty() {
                button::Size::Icon
            } else {
                button::Size::Compact
            };
            button::paint(buf, *area, &face, look, size, state, self.images.as_mut());
        });
    }

    fn icon_texts<'r>(&self, row: &'r Row, compact: Look) -> Vec<(String, Style, &'r BuiltIcon)> {
        let icons: Vec<(String, Style, &BuiltIcon)> = row
            .icons
            .iter()
            .map(|icon| {
                let face = icon.face();
                let (red, green, blue) = icon.kind.rgb;
                let text = if icon.label.is_empty() {
                    " ".repeat(usize::from(button::ICON_WIDTH))
                } else {
                    let width = button::place(Rect::new(0, 0, u16::MAX, 1), compact, &[face])[0]
                        .map_or(0, |rect| rect.width);
                    " ".repeat(usize::from(width) + 1)
                };
                (
                    text,
                    Style::default().fg(Color::Rgb(red, green, blue)),
                    icon,
                )
            })
            .collect();
        icons
    }

    fn bind_bar_buttons(
        &mut self,
        built: &Built,
        focused: Option<&RowRef>,
        now: u64,
    ) -> Vec<BuiltButton> {
        let none = SourceData::default();
        let panel = self.def.panels.get(&built.id);
        let data = panel
            .and_then(|panel| self.panel_data(panel))
            .unwrap_or(&none);
        let refresh = panel.and_then(|panel| panel.source.as_ref());
        let focused = focused.and_then(|at| self.data.get(&*at.source)?.items.get(at.index));
        let (enabled, disabled): (Vec<BuiltButton>, Vec<BuiltButton>) = built
            .buttons
            .iter()
            .filter_map(|b| match &b.row {
                Some(button) => self.bind_row_button(b, button, focused, data, refresh, now),
                None => Some(b.clone()),
            })
            .partition(|b| b.enabled);
        self.inert.extend(disabled.into_iter().map(|b| b.key));
        enabled
    }

    /// Leaves out the last buttons until the others share one line; the keys of all still work.
    fn keep_one_line(&mut self, buttons: &mut Vec<BuiltButton>, look: Look, width: u16) {
        self.bindings
            .extend(buttons.iter().filter_map(|b| match &b.press {
                Press::Fire(bound) => Some((b.key.clone(), bound.clone())),
                Press::Open(_) => None,
            }));
        let height = |buttons: &[BuiltButton]| {
            let faces: Vec<Face<'_>> = buttons.iter().map(BuiltButton::face).collect();
            button::get_bar_height(width, look, &faces)
        };
        while buttons.len() > 1 && height(buttons) > height(&buttons[..1]) {
            buttons.pop();
        }
    }

    fn draw_buttons(
        &mut self,
        built: &Built,
        buttons: &[BuiltButton],
        size: button::Size,
        footer: Option<&Line>,
        inner: Rect,
        buf: &mut Buffer,
    ) {
        let (x, w, bottom) = (inner.x, inner.width, inner.bottom());
        let panel = self.def.panels.get(&built.id);
        let faces: Vec<Face<'_>> = buttons.iter().map(BuiltButton::face).collect();
        let trim = u16::from(built.flush);
        let height = if size == button::Size::Icon {
            button::get_icon_bar_height(w, faces.len())
        } else {
            button::get_bar_height(w, built.look, &faces)
        };
        let lift = u16::from(built.lift);
        let top =
            bottom.saturating_sub(u16::from(footer.is_some()) + height.saturating_sub(trim + lift));
        if let Some(footer) = footer
            && top < bottom
        {
            footer.draw(buf, x, top, w, Style::default());
        }
        let y = top + u16::from(footer.is_some());
        if !buttons.is_empty() && y < bottom {
            let area = button::get_bar_area(Rect::new(
                x,
                y.saturating_sub(lift),
                w,
                bottom - y + trim + lift,
            ));
            let natural = if size == button::Size::Icon {
                button::place_icons(area, faces.len())
            } else {
                button::place(area, built.look, &faces)
            };
            let placed = if panel.is_some_and(|p| p.buttons_align.as_deref() == Some("right")) {
                button::align_right(area, &natural)
            } else {
                natural
            };
            button::draw_separators(buf, built.look, &placed);
            for ((b, face), rect) in buttons.iter().zip(&faces).zip(placed) {
                let Some(rect) = rect else { continue };
                let index = self.focusable.len();
                let firing = matches!(b.press, Press::Fire(_));
                let state = State {
                    hover: covers(rect, self.hover),
                    selected: firing && !self.in_rows && self.focus == Some(index),
                    pressed: covers(rect, self.pressed),
                    disabled: false,
                };
                button::paint(
                    buf,
                    rect,
                    face,
                    built.look,
                    size,
                    state,
                    self.images.as_mut(),
                );
                self.bar_buttons.push((rect, b.clone()));
                match &b.press {
                    Press::Fire(bound) => {
                        self.focusable.push(bound.clone());
                        self.hits.push(Hit {
                            area: rect,
                            bound: bound.clone(),
                            row: None,
                        });
                        self.bindings.insert(b.key.clone(), bound.clone());
                    }
                    Press::Open(source) => self
                        .menus
                        .push((b.key.clone(), Dropdown::new(source, &b.label, rect))),
                }
            }
        }
    }

    fn bind_row_button(
        &self,
        built: &BuiltButton,
        button: &Button,
        row: Option<&Record>,
        data: &SourceData,
        refresh: Option<&String>,
        now: u64,
    ) -> Option<BuiltButton> {
        let vars = self.vars(Some(data), row, now, 0);
        let holds =
            |expr: Option<&str>| expr.is_none_or(|e| self.holds_expr(&filled(e, &vars), &vars));
        let inactive = BuiltButton {
            enabled: false,
            ..built.clone()
        };
        holds(button.when.as_deref()).then(|| {
            let spec = ActionSpec {
                when: None,
                ..button.spec()
            };
            row.and_then(|row| self.bind(&spec, Some(row), data, refresh, now))
                .map_or(inactive, |bound| BuiltButton {
                    label: Template::render(&button.label, &vars),
                    press: Press::Fire(bound),
                    enabled: holds(button.enabled.as_deref()),
                    ..built.clone()
                })
        })
    }

    /// btop's box: `╭─title ──╮`, `│` down both sides, and `╰─ hint footer ──╯`.
    fn frame(&mut self, built: &Built, rect: Rect, buf: &mut Buffer) -> Vec<Hit> {
        let border = built.border.unwrap_or_else(Theme::border);
        let (x, w) = (rect.x, usize::from(rect.width));
        let last_y = rect.y + rect.height - 1;
        let room = w.saturating_sub(4);
        let full = to_title_line(&built.title_parts, built.title_style);
        let title = if full.width() > room {
            full.fit(room, false, built.title_style)
        } else {
            full
        };
        let title_width = title.width();
        let columns = u16::try_from(room).unwrap_or(u16::MAX);
        let title_hits = get_title_hits(
            &built.title_parts,
            &title,
            x.saturating_add(2),
            rect.y,
            columns,
        );
        let chips = get_title_chips(
            &built.title_parts,
            &title,
            x.saturating_add(2),
            rect.y,
            columns,
        );
        let mut top = Line::new();
        top.push("╭─", border);
        top.spans.extend(title.spans);
        top.push(" ", built.title_style).push(
            format!("{}╮", "─".repeat(w.saturating_sub(3 + title_width + 1))),
            border,
        );
        top.draw(buf, x, rect.y, rect.width, Style::default());
        self.paint_chips(&chips, buf);
        for y in rect.y + 1..last_y {
            Line::new()
                .push("│", border)
                .draw(buf, x, y, 1, Style::default());
            Line::new()
                .push("│", border)
                .draw(buf, x + rect.width - 1, y, 1, Style::default());
        }
        let hint = built
            .hint
            .as_deref()
            .filter(|h| built.last && !h.is_empty());
        let footer = built
            .footer
            .as_ref()
            .map(|f| f.plain().trim().to_owned())
            .filter(|f| !f.is_empty());
        let mut bottom = Line::new();
        bottom.push("╰─", border);
        let room = w.saturating_sub(5);
        let mut used = 0;
        if hint.is_some() || footer.is_some() {
            bottom.push(" ", Theme::dim());
            if let Some(hint) = hint {
                let hint = text::cut(hint, room);
                used += text::width(&hint);
                bottom.push(hint, Theme::get("cyan"));
            }
            if let Some(footer) = footer {
                let sep = if used > 0 { " " } else { "" };
                let footer = text::cut(&format!("{sep}{footer}"), room.saturating_sub(used));
                used += text::width(&footer);
                bottom.push(footer, Theme::dim());
            }
            bottom.push(" ", Theme::dim());
            used += 2;
        }
        bottom.push(
            format!("{}╯", "─".repeat(w.saturating_sub(3 + used))),
            border,
        );
        bottom.draw(buf, x, last_y, rect.width, Style::default());
        title_hits
    }

    pub(super) fn draw_confirm(
        question: &str,
        look: Look,
        hover: Option<(u16, u16)>,
        area: Rect,
        buf: &mut Buffer,
        mut images: Option<&mut Images>,
    ) -> [Rect; 2] {
        let [column] = Layout::horizontal([Constraint::Percentage(80)])
            .flex(Flex::Center)
            .areas(area);
        let text_width = usize::from(column.width.saturating_sub(4).max(1));
        let text_rows =
            u16::try_from(question.chars().count().div_ceil(text_width).max(1)).unwrap_or(u16::MAX);
        let choices = [(0, "y", "Yes", "finish"), (1, "n", "No", "close")];
        let faces = choices.map(|(_, key, label, kind)| Face {
            key,
            label,
            kind: Theme::button_kind(kind).unwrap_or(crate::theme::BUTTON_KINDS[0].1),
        });
        let bar_height = button::get_bar_height(column.width.saturating_sub(2), look, &faces);
        let [modal] = Layout::vertical([Constraint::Length(
            text_rows.saturating_add(bar_height).saturating_add(3),
        )])
        .flex(Flex::Center)
        .areas(column);
        Clear.render(modal, buf);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Theme::warn())
            .title(" Confirm ");
        let inner = block.inner(modal);
        block.render(modal, buf);
        Paragraph::new(question)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true })
            .render(
                Rect {
                    x: inner.x.saturating_add(1),
                    y: inner.y.saturating_add(1),
                    width: inner.width.saturating_sub(2),
                    height: inner.height.saturating_sub(1),
                },
                buf,
            );
        let bar = button::get_bar_area(Rect {
            y: inner.bottom().saturating_sub(bar_height).max(inner.y),
            height: inner.height.min(bar_height),
            ..inner
        });
        let placed = button::place(bar, look, &faces);
        let rects = match (
            placed.first().copied().flatten(),
            placed.get(1).copied().flatten(),
        ) {
            (Some(yes), Some(no)) if yes.y == no.y => {
                let free = bar.width.saturating_sub(yes.width.saturating_add(no.width));
                let yes = Rect {
                    x: bar.x.saturating_add(free / 4),
                    ..yes
                };
                [
                    Some(yes),
                    Some(Rect {
                        x: yes.right().saturating_add(free / 2),
                        ..no
                    }),
                ]
            }
            (yes, no) => [yes, no],
        };
        let size = button::get_bar_size(bar, look, &faces);
        choices.map(|(index, ..)| {
            let rect = rects.get(index).copied().flatten().unwrap_or_default();
            let state = State {
                hover: covers(rect, hover),
                ..State::default()
            };
            if !rect.is_empty() {
                button::paint(
                    buf,
                    rect,
                    &faces[index],
                    look,
                    size,
                    state,
                    images.as_deref_mut(),
                );
            }
            rect
        })
    }

    /// A centered box; long lines wrap to the area's width.
    pub(super) fn modal(lines: &[&str], area: Rect, buf: &mut Buffer) {
        let room = usize::from(area.width.saturating_sub(4)).max(1);
        let wrapped: Vec<String> = lines.iter().flat_map(|line| wrap(line, room)).collect();
        let inner = wrapped.iter().map(|l| text::width(l)).max().unwrap_or(0);
        let width = (inner + 4).min(usize::from(area.width)) as u16;
        let x = area.x + (area.width - width) / 2;
        let top = area.y + area.height.saturating_sub(wrapped.len() as u16 + 2) / 2;
        let style = Style::default().fg(Color::Black).bg(Color::Yellow);
        for (i, line) in std::iter::once(String::new())
            .chain(wrapped)
            .chain(std::iter::once(String::new()))
            .enumerate()
        {
            let y = top + i as u16;
            if y >= area.y + area.height {
                break;
            }
            Line::new()
                .push(format!("  {line}"), style)
                .draw(buf, x, y, width, style);
        }
    }
}
