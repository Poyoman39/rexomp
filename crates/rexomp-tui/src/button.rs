//! Buttons (§17.3): five designs, the one in use set by `ui.button_style`. `two-tone` and
//! `outline` draw as Johan's rexomp 0.x buttons (`src/button.rs`); the other three come from his
//! design sheet. Every design is 3 rows tall, and the whole drawn box is the mouse hit-box.

use std::iter;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Clear, Widget};

use crate::text;
use crate::theme::{ButtonKind, Theme};

pub const HEIGHT: u16 = 3;
const MIN_WIDTH: u16 = 18;
const CYAN: Color = Color::Rgb(86, 196, 220);
const WHITE: Color = Color::Rgb(236, 238, 242);
const TEXT: Color = Color::Rgb(200, 202, 208);
const MUTED: Color = Color::Rgb(110, 112, 120);
const GREY: (u8, u8, u8) = (88, 88, 96);
const DISABLED: (u8, u8, u8) = (60, 62, 68);
const BADGE: Color = Color::Rgb(70, 76, 90);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonStyle {
    TopIcon,
    Outline,
    Pill,
    Notch,
    #[default]
    TwoTone,
}

impl ButtonStyle {
    pub const ALL: [ButtonStyle; 5] = [
        ButtonStyle::TopIcon,
        ButtonStyle::Outline,
        ButtonStyle::Pill,
        ButtonStyle::Notch,
        ButtonStyle::TwoTone,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ButtonStyle::TopIcon => "top-icon",
            ButtonStyle::Outline => "outline",
            ButtonStyle::Pill => "pill",
            ButtonStyle::Notch => "notch",
            ButtonStyle::TwoTone => "two-tone",
        }
    }

    pub fn parse(name: &str) -> Option<ButtonStyle> {
        Self::ALL.into_iter().find(|style| style.name() == name)
    }

    fn caption(self) -> &'static str {
        match self {
            ButtonStyle::TopIcon => {
                "outline, icon on the top border, key badge on the bottom border"
            }
            ButtonStyle::Outline => {
                "colored outline + icon inside, key on the border, fills on hover"
            }
            ButtonStyle::Pill => "filled pill, icon in a darker left cap, key badge at the end",
            ButtonStyle::Notch => "outline with a colored left notch holding the icon",
            ButtonStyle::TwoTone => "two-tone pill: colored icon segment + neutral label segment",
        }
    }
}

/// The design in use and whether icons show (`ui.icons = false`: the key letter replaces them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub style: ButtonStyle,
    pub icons: bool,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            style: ButtonStyle::default(),
            icons: true,
        }
    }
}

impl Look {
    /// From `ui.button_style` and `ui.icons`; an unknown style warns and falls back, never blocks.
    pub fn from_config(style: Option<&str>, icons: Option<bool>) -> (Look, Option<String>) {
        let parsed = style.map(ButtonStyle::parse);
        let warning = match (style, parsed) {
            (Some(name), Some(None)) => Some(format!(
                "unknown ui.button_style \"{name}\": using {} (one of {})",
                ButtonStyle::default().name(),
                ButtonStyle::ALL.map(ButtonStyle::name).join(", ")
            )),
            _ => None,
        };
        let look = Look {
            style: parsed.flatten().unwrap_or_default(),
            icons: icons.unwrap_or(true),
        };
        (look, warning)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The mouse is over it.
    pub hover: bool,
    /// Keyboard focus.
    pub selected: bool,
    /// The mouse button is down on it.
    pub pressed: bool,
    pub disabled: bool,
}

impl State {
    pub const NAMES: [&'static str; 5] = ["normal", "hover", "selected", "pressed", "disabled"];

    pub fn named(name: &str) -> State {
        State {
            hover: name == "hover",
            selected: name == "selected",
            pressed: name == "pressed",
            disabled: name == "disabled",
        }
    }
}

/// What a button shows.
#[derive(Clone, Copy, Debug)]
pub struct Face<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub kind: ButtonKind,
}

impl Face<'_> {
    fn key(&self) -> String {
        if self.key == "Enter" {
            "⏎".to_owned()
        } else {
            self.key.to_owned()
        }
    }

    fn glyph(&self, look: Look) -> String {
        if look.icons {
            self.kind.icon.to_string()
        } else {
            self.key()
        }
    }

    fn base(&self, state: State) -> (u8, u8, u8) {
        if state.disabled {
            DISABLED
        } else {
            self.kind.rgb
        }
    }
}

pub fn width(label: &str) -> u16 {
    let label = u16::try_from(text::width(label)).unwrap_or(u16::MAX);
    MIN_WIDTH.max(label.saturating_add(7))
}

/// Buttons flow left to right with one blank column between them, wrapping to new rows;
/// `None` for one that does not fit in `area`.
pub fn place(area: Rect, widths: &[u16]) -> Vec<Option<Rect>> {
    let lines = get_lines(area.width, widths);
    let sizes = get_justified_widths(area.width, widths, &lines);
    lines
        .iter()
        .zip(&sizes)
        .scan((0u16, 0u16), |(current, x), (&line, &w)| {
            let left = if line == *current { *x } else { 0 };
            (*current, *x) = (line, left.saturating_add(w).saturating_add(1));
            Some(Rect::new(
                area.x.saturating_add(left),
                area.y.saturating_add(line.saturating_mul(HEIGHT)),
                w,
                HEIGHT,
            ))
        })
        .map(|rect| {
            (rect.right() <= area.right() && rect.bottom() <= area.bottom()).then_some(rect)
        })
        .collect()
}

fn get_lines(width: u16, widths: &[u16]) -> Vec<u16> {
    widths
        .iter()
        .scan((0u16, 0u16), |(line, used), &w| {
            let full_line = *used > 0 && used.saturating_add(w) > width;
            (*line, *used) = if full_line {
                (line.saturating_add(1), w.saturating_add(1))
            } else {
                (*line, used.saturating_add(w).saturating_add(1))
            };
            Some(*line)
        })
        .collect()
}

fn get_justified_widths(width: u16, widths: &[u16], lines: &[u16]) -> Vec<u16> {
    let last = lines.last().copied().unwrap_or(0);
    if last == 0 {
        return widths.to_vec();
    }
    let full: Vec<Vec<u16>> = (0..last)
        .map(|line| grow_line(width, widths, lines, line, None))
        .collect();
    let widest = full.last().and_then(|above| above.iter().max().copied());
    full.into_iter()
        .chain(iter::once(grow_line(width, widths, lines, last, widest)))
        .flatten()
        .collect()
}

fn grow_line(
    width: u16,
    widths: &[u16],
    lines: &[u16],
    line: u16,
    widest: Option<u16>,
) -> Vec<u16> {
    let naturals: Vec<u16> = widths
        .iter()
        .zip(lines)
        .filter(|(_, at)| **at == line)
        .map(|(w, _)| *w)
        .collect();
    let count = u16::try_from(naturals.len()).unwrap_or(u16::MAX);
    let taken = naturals
        .iter()
        .fold(count.saturating_sub(1), |sum, w| sum.saturating_add(*w));
    let free = width.saturating_sub(taken);
    naturals
        .iter()
        .zip(0u16..)
        .map(|(&natural, index)| {
            let extra = free / count + u16::from(index < free % count);
            let max = widest.map_or(u16::MAX, |above| above.max(natural));
            natural.saturating_add(extra).min(max)
        })
        .collect()
}

/// The rows of buttons the widths need at this width.
pub fn rows(width: u16, widths: &[u16]) -> u16 {
    place(Rect::new(0, 0, width, u16::MAX), widths)
        .iter()
        .flatten()
        .map(|rect| rect.y / HEIGHT + 1)
        .max()
        .unwrap_or(0)
}

pub fn draw(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look, state: State) {
    if area.width < 8 || area.height < HEIGHT {
        return;
    }
    let area = Rect::new(area.x, area.y, area.width, HEIGHT);
    Clear.render(area, buf);
    match look.style {
        ButtonStyle::TopIcon => top_icon(buf, area, face, look, state),
        ButtonStyle::Outline => outline(buf, area, face, look, state),
        ButtonStyle::Pill => pill(buf, area, face, look, state),
        ButtonStyle::Notch => notch(buf, area, face, look, state),
        ButtonStyle::TwoTone => two_tone(buf, area, face, look, state),
    }
    clear_edge_backgrounds(buf, area);
}

fn clear_edge_backgrounds(buf: &mut Buffer, area: Rect) {
    let columns = [area.x, area.right() - 1];
    columns
        .iter()
        .flat_map(|&x| (area.y..area.bottom()).map(move |y| (x, y)))
        .for_each(|position| {
            let cell = &mut buf[position];
            if cell.symbol() == " " && cell.bg != Color::Reset {
                let color = cell.bg;
                cell.set_symbol("█").set_fg(color).set_bg(Color::Reset);
            }
        });
}

fn shade((red, green, blue): (u8, u8, u8), factor: f32) -> Color {
    let scale = |channel: u8| (f32::from(channel) * factor).clamp(0.0, 255.0) as u8;
    Color::Rgb(scale(red), scale(green), scale(blue))
}

fn put(buf: &mut Buffer, x: u16, y: u16, text: &str, style: Style) {
    buf.set_string(x, y, text, style);
}

fn fill(buf: &mut Buffer, area: Rect, style: Style) {
    buf.set_style(area, style);
}

fn inner(area: Rect) -> Rect {
    Rect::new(area.x + 1, area.y + 1, area.width.saturating_sub(2), 1)
}

fn rounded(buf: &mut Buffer, area: Rect, style: Style) {
    let (x, y, w) = (area.x, area.y, usize::from(area.width));
    let rule = "─".repeat(w.saturating_sub(2));
    put(buf, x, y, &format!("╭{rule}╮"), style);
    put(buf, x, y + 1, "│", style);
    put(buf, x + area.width - 1, y + 1, "│", style);
    put(buf, x, y + 2, &format!("╰{rule}╯"), style);
}

/// `text` centered in `area`'s single row.
fn centered(buf: &mut Buffer, area: Rect, spans: &[(String, Style)]) {
    let total: usize = spans.iter().map(|(t, _)| text::width(t)).sum();
    let mut x =
        area.x + u16::try_from(usize::from(area.width).saturating_sub(total) / 2).unwrap_or(0);
    for (text, style) in spans {
        let shown = text::cut(text, usize::from(area.right().saturating_sub(x)));
        put(buf, x, area.y, &shown, *style);
        x += u16::try_from(text::width(&shown)).unwrap_or(0);
    }
}

fn label_style(state: State) -> Style {
    let style = if state.disabled {
        Style::new().fg(MUTED)
    } else if state.hover || state.selected || state.pressed {
        Style::new().fg(WHITE).add_modifier(Modifier::BOLD)
    } else {
        Style::new().fg(TEXT)
    };
    if state.selected {
        style
            .add_modifier(Modifier::UNDERLINED)
            .underline_color(CYAN)
    } else {
        style
    }
}

/// The small filled key badge of `top-icon` and `notch`, on the bottom border at the right.
fn badge(buf: &mut Buffer, area: Rect, face: &Face<'_>, state: State) {
    let style = if state.disabled {
        Style::new().bg(shade(DISABLED, 1.0)).fg(MUTED)
    } else if state.selected {
        Style::new()
            .bg(CYAN)
            .fg(Color::Black)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::new()
            .bg(BADGE)
            .fg(WHITE)
            .add_modifier(Modifier::BOLD)
    };
    let key = format!(" {} ", face.key());
    let x = area.right() - 2 - u16::try_from(text::width(&key)).unwrap_or(3);
    put(buf, x, area.y + 2, &key, style);
}

/// The border of the plain-outline designs: grey, the kind's color on hover, cyan when focused.
fn frame_color(face: &Face<'_>, state: State) -> Color {
    if state.disabled {
        shade(DISABLED, 1.0)
    } else if state.selected {
        CYAN
    } else if state.hover || state.pressed {
        shade(face.kind.rgb, 1.25)
    } else {
        shade(GREY, 1.0)
    }
}

fn top_icon(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look, state: State) {
    rounded(buf, area, Style::new().fg(frame_color(face, state)));
    if state.pressed {
        fill(
            buf,
            inner(area),
            Style::new().bg(shade(face.kind.rgb, 0.55)),
        );
    }
    let icon = if state.disabled {
        MUTED
    } else {
        shade(face.base(state), 1.6)
    };
    put(
        buf,
        area.x + 2,
        area.y,
        &format!(" {} ", face.glyph(look)),
        Style::new().fg(icon).add_modifier(Modifier::BOLD),
    );
    centered(
        buf,
        inner(area),
        &[(face.label.to_owned(), label_style(state))],
    );
    if look.icons {
        badge(buf, area, face, state);
    }
}

fn outline(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look, state: State) {
    let filled = (state.hover || state.selected || state.pressed) && !state.disabled;
    let color = if state.disabled {
        shade(DISABLED, 1.0)
    } else {
        shade(face.kind.rgb, 1.25)
    };
    rounded(buf, area, Style::new().fg(color));
    if filled {
        let bg = if state.pressed {
            shade(face.kind.rgb, 0.8)
        } else {
            color
        };
        fill(buf, inner(area), Style::new().bg(bg));
    }
    let ink = if state.disabled {
        MUTED
    } else if filled {
        WHITE
    } else {
        color
    };
    if look.icons {
        let cap = format!(" {} ", face.key());
        let x = area.right() - 2 - u16::try_from(text::width(&cap)).unwrap_or(3);
        put(
            buf,
            x,
            area.y,
            &cap,
            Style::new().fg(ink).add_modifier(Modifier::BOLD),
        );
    }
    let label = if filled && !state.selected {
        Style::new().fg(WHITE).add_modifier(Modifier::BOLD)
    } else {
        label_style(state)
    };
    centered(
        buf,
        inner(area),
        &[
            (
                face.glyph(look),
                Style::new().fg(ink).add_modifier(Modifier::BOLD),
            ),
            ("  ".to_owned(), Style::new()),
            (face.label.to_owned(), label),
        ],
    );
}

/// Half-block caps above and below a one-row pill, so it reads as rounded (Johan's `pill_edges`).
fn pill_edges(buf: &mut Buffer, area: Rect, colors: &[Color]) {
    let last = colors.len().saturating_sub(1);
    for (index, &color) in colors.iter().enumerate() {
        let (top, bottom) = match index {
            0 => ("▗", "▝"),
            _ if index == last => ("▖", "▘"),
            _ => ("▄", "▀"),
        };
        let x = area.x + u16::try_from(index).unwrap_or(0);
        put(buf, x, area.y, top, Style::new().fg(color));
        put(buf, x, area.y + 2, bottom, Style::new().fg(color));
    }
    [
        (area.x, colors.first(), "▐"),
        (area.right() - 1, colors.last(), "▌"),
    ]
    .into_iter()
    .filter_map(|(x, color, side)| color.map(|&color| (x, color, side)))
    .for_each(|(x, color, side)| {
        put(
            buf,
            x,
            area.y + 1,
            side,
            Style::new().fg(color).bg(Color::Reset),
        );
    });
}

fn pill(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look, state: State) {
    let base = face.base(state);
    let body = shade(
        base,
        if state.pressed {
            0.8
        } else if state.hover {
            1.2
        } else {
            1.0
        },
    );
    let cap = shade(base, 0.6);
    let end = shade(base, 0.75);
    let badge = if look.icons { 3 } else { 0 };
    let colors: Vec<Color> = (0..area.width)
        .map(|i| {
            if i < 3 {
                cap
            } else if i >= area.width - badge {
                end
            } else {
                body
            }
        })
        .collect();
    let y = area.y + 1;
    let ink = if state.disabled { MUTED } else { WHITE };
    put(
        buf,
        area.x,
        y,
        &format!(" {} ", face.glyph(look)),
        Style::new().bg(cap).fg(ink).add_modifier(Modifier::BOLD),
    );
    let body_area = Rect::new(area.x + 3, y, area.width - 3 - badge, 1);
    fill(buf, body_area, Style::new().bg(body));
    let label = Style::new().bg(body).fg(ink).add_modifier(Modifier::BOLD);
    let label = if state.selected {
        label
            .add_modifier(Modifier::UNDERLINED)
            .underline_color(CYAN)
    } else {
        label
    };
    centered(buf, body_area, &[(face.label.to_owned(), label)]);
    if look.icons {
        put(
            buf,
            area.right() - 3,
            y,
            &format!(" {} ", face.key()),
            Style::new().bg(end).fg(ink).add_modifier(Modifier::BOLD),
        );
    }
    pill_edges(buf, area, &colors);
}

fn notch(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look, state: State) {
    rounded(buf, area, Style::new().fg(frame_color(face, state)));
    if state.pressed {
        fill(
            buf,
            inner(area),
            Style::new().bg(shade(face.kind.rgb, 0.55)),
        );
    }
    let base = face.base(state);
    let color = shade(
        base,
        if state.pressed {
            0.8
        } else if state.hover {
            1.2
        } else {
            1.0
        },
    );
    for y in area.y..area.y + HEIGHT {
        put(buf, area.x, y, "   ", Style::new().bg(color));
    }
    let ink = if state.disabled { MUTED } else { WHITE };
    put(
        buf,
        area.x + 1,
        area.y + 1,
        &face.glyph(look),
        Style::new().bg(color).fg(ink).add_modifier(Modifier::BOLD),
    );
    let label_area = Rect::new(area.x + 3, area.y + 1, area.width - 4, 1);
    centered(
        buf,
        label_area,
        &[(face.label.to_owned(), label_style(state))],
    );
    if look.icons {
        badge(buf, area, face, state);
    }
}

fn two_tone(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look, state: State) {
    let base = face.base(state);
    let segment = shade(
        base,
        if state.pressed {
            0.8
        } else if state.selected {
            1.35
        } else {
            1.0
        },
    );
    let body = if state.pressed {
        Color::Rgb(40, 44, 52)
    } else if state.hover {
        Color::Rgb(70, 76, 90)
    } else {
        Color::Rgb(50, 54, 64)
    };
    let colors: Vec<Color> = (0..area.width)
        .map(|i| if i < 3 { segment } else { body })
        .collect();
    let (x, y, width) = (area.x, area.y + 1, area.width);
    let ink = if state.disabled { MUTED } else { WHITE };
    put(
        buf,
        x,
        y,
        &format!(" {} ", face.glyph(look)),
        Style::new()
            .bg(segment)
            .fg(ink)
            .add_modifier(Modifier::BOLD),
    );
    fill(
        buf,
        Rect::new(x + 3, y, width - 3, 1),
        Style::new().bg(body).fg(ink),
    );
    let label_width = u16::try_from(text::width(face.label)).unwrap_or(u16::MAX);
    let group = label_width + if look.icons { 2 } else { 0 };
    let start = x + 3 + (width - 3).saturating_sub(group) / 2;
    let label = Style::new().bg(body).fg(ink).add_modifier(Modifier::BOLD);
    let label = if state.selected {
        label
            .add_modifier(Modifier::UNDERLINED)
            .underline_color(CYAN)
    } else {
        label
    };
    let shown = text::cut(
        face.label,
        usize::from(area.right().saturating_sub(start + 2)),
    );
    put(buf, start, y, &shown, label);
    if look.icons {
        let key = if state.disabled {
            MUTED
        } else if state.hover || state.selected {
            WHITE
        } else {
            shade(face.kind.rgb, 1.6)
        };
        put(
            buf,
            start + label_width + 1,
            y,
            &face.key(),
            Style::new().fg(key).bg(body).add_modifier(Modifier::BOLD),
        );
    }
    pill_edges(buf, area, &colors);
}

/// `rexomp dashboard demo buttons`: every design in every state, side by side.
pub fn demo(icons: bool, current: Option<ButtonStyle>) -> Buffer {
    let faces = [
        ("e", "Open in Zed", "editor"),
        ("t", "Open ticket", "ticket"),
        ("p", "Open PR", "pr"),
        ("w", "Wrap", "finish"),
        ("d", "Delete", "remove"),
    ];
    let widths: Vec<u16> = faces.iter().map(|(_, label, _)| width(label)).collect();
    let total = widths.iter().sum::<u16>() + widths.len() as u16 + 1;
    let height = 2 + ButtonStyle::ALL.len() as u16 * (HEIGHT + 2);
    let mut buf = Buffer::empty(Rect::new(0, 0, total.max(80), height));
    let mut states = String::from(" states, left to right: ");
    states.push_str(&State::NAMES.join(" · "));
    put(&mut buf, 0, 0, &states, Theme::dim());
    put(
        &mut buf,
        0,
        1,
        &format!(
            " icons {}",
            if icons {
                "on"
            } else {
                "off (ui.icons = false)"
            }
        ),
        Theme::dim(),
    );
    for (row, style) in ButtonStyle::ALL.into_iter().enumerate() {
        let y = 2 + row as u16 * (HEIGHT + 2);
        let mark = if current == Some(style) {
            "  ← in use"
        } else {
            ""
        };
        put(
            &mut buf,
            1,
            y + 1,
            &format!("{} — {}: {}{mark}", row + 1, style.name(), style.caption()),
            Theme::title(),
        );
        let look = Look { style, icons };
        let mut x = 1;
        for ((key, label, kind), (w, state)) in faces.iter().zip(widths.iter().zip(State::NAMES)) {
            let kind = Theme::button_kind(kind).unwrap_or(crate::theme::BUTTON_KINDS[0].1);
            let face = Face { key, label, kind };
            draw(
                &mut buf,
                Rect::new(x, y + 2, *w, HEIGHT),
                &face,
                look,
                State::named(state),
            );
            x += w + 1;
        }
    }
    buf
}

#[cfg(test)]
mod tests;
