//! Buttons (§17.3): four designs, the one in use set by `ui.button_style`. `two-tone` and
//! `outline` draw as Johan's rexomp 0.x buttons (`src/button.rs`); `left-bar` is a rounded outline
//! with a colored left bar; `marker` is a felt-tip doodle. Every design is 3 rows tall, or one row
//! when compact (`ui.button_compact`): a two-tone pill without its caps, a marker row between its
//! side strokes, or plain `icon key label` text for the other two. The whole drawn box is the
//! mouse hit-box.

use std::hash::{DefaultHasher, Hash, Hasher};

use fastrand::Rng;
use ratatui::buffer::Buffer;
use ratatui::layout::{Margin, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::widgets::{Clear, Widget};

use crate::text;
use crate::theme::{ButtonKind, Theme};

pub mod images;

use images::Images;

pub const HEIGHT: u16 = 3;
pub const ICON_WIDTH: u16 = 3;
const MARGIN: u16 = 1;
const CYAN: Color = Color::Rgb(86, 196, 220);
pub(crate) const WHITE_INK: (u8, u8, u8) = (236, 238, 242);
const WHITE: Color = Color::Rgb(WHITE_INK.0, WHITE_INK.1, WHITE_INK.2);
const TEXT: Color = Color::Rgb(200, 202, 208);
const MUTED: Color = Color::Rgb(110, 112, 120);
const GREY: (u8, u8, u8) = (88, 88, 96);
const DISABLED: (u8, u8, u8) = (60, 62, 68);
const WHITE_RGB: (u8, u8, u8) = (255, 255, 255);
const BLACK: (u8, u8, u8) = (0, 0, 0);
const MARKER_STROKES: [&str; 5] = ["━", "━", "━", "─", "╍"];
const MARKER_CORNERS: [&str; 3] = ["╋", "┿", "╂"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonStyle {
    #[default]
    TwoTone,
    LeftBar,
    Outline,
    Marker,
}

impl ButtonStyle {
    pub const ALL: [ButtonStyle; 4] = [
        ButtonStyle::TwoTone,
        ButtonStyle::LeftBar,
        ButtonStyle::Outline,
        ButtonStyle::Marker,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ButtonStyle::TwoTone => "two-tone",
            ButtonStyle::LeftBar => "left-bar",
            ButtonStyle::Outline => "outline",
            ButtonStyle::Marker => "marker",
        }
    }

    pub fn parse(name: &str) -> Option<ButtonStyle> {
        Self::ALL.into_iter().find(|style| style.name() == name)
    }

    fn caption(self) -> &'static str {
        match self {
            ButtonStyle::TwoTone => "two-tone pill: colored icon segment + neutral label segment",
            ButtonStyle::LeftBar => "thin rounded outline with a colored bar on the left edge",
            ButtonStyle::Outline => {
                "colored outline + icon inside, key on the border, fills on hover"
            }
            ButtonStyle::Marker => {
                "felt-tip doodle: heavy uneven strokes, crossing corners, streaky kind-colored fill"
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Compact {
    #[default]
    Auto,
    Always,
    Never,
}

impl Compact {
    pub const ALL: [Compact; 3] = [Compact::Auto, Compact::Always, Compact::Never];

    pub fn name(self) -> &'static str {
        match self {
            Compact::Auto => "auto",
            Compact::Always => "always",
            Compact::Never => "never",
        }
    }

    pub fn parse(name: &str) -> Option<Compact> {
        Self::ALL.into_iter().find(|compact| compact.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Size {
    Full,
    Compact,
    Icon,
}

impl Size {
    pub fn rows(self) -> u16 {
        match self {
            Size::Full => HEIGHT,
            Size::Compact | Size::Icon => 1,
        }
    }
}

/// The design in use, whether icons show (`ui.icons = false`: the key letter replaces them) and
/// when bars draw compact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub style: ButtonStyle,
    pub icons: bool,
    pub compact: Compact,
    pub images: bool,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            style: ButtonStyle::default(),
            icons: true,
            compact: Compact::default(),
            images: false,
        }
    }
}

impl Look {
    /// From `ui.button_style`, `ui.icons` and `ui.button_compact`; an unknown value warns and falls
    /// back, never blocks.
    pub fn from_config(
        style: Option<&str>,
        icons: Option<bool>,
        compact: Option<&str>,
        images: Option<bool>,
    ) -> (Look, Option<String>) {
        let warnings: Vec<String> = [
            unknown(
                "button_style",
                style.filter(|name| ButtonStyle::parse(name).is_none()),
                ButtonStyle::default().name(),
                &ButtonStyle::ALL.map(ButtonStyle::name),
            ),
            unknown(
                "button_compact",
                compact.filter(|name| Compact::parse(name).is_none()),
                Compact::default().name(),
                &Compact::ALL.map(Compact::name),
            ),
        ]
        .into_iter()
        .flatten()
        .collect();
        let look = Look {
            style: style.and_then(ButtonStyle::parse).unwrap_or_default(),
            icons: icons.unwrap_or(true),
            compact: compact.and_then(Compact::parse).unwrap_or_default(),
            images: images.unwrap_or(true),
        };
        (look, (!warnings.is_empty()).then(|| warnings.join("; ")))
    }

    pub fn has_images(self) -> bool {
        self.images && self.style != ButtonStyle::Outline
    }
}

fn unknown(key: &str, refused: Option<&str>, default: &str, all: &[&str]) -> Option<String> {
    refused.map(|name| {
        format!(
            "unknown ui.{key} \"{name}\": using {default} (one of {})",
            all.join(", ")
        )
    })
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

    pub fn glyph(&self, look: Look) -> String {
        if look.icons {
            self.kind.icon.to_string()
        } else {
            self.key()
        }
    }

    fn base(&self, state: State) -> (u8, u8, u8) {
        if state.disabled {
            scale(self.kind.rgb, 0.55)
        } else {
            self.kind.rgb
        }
    }
}

pub fn width(label: &str) -> u16 {
    u16::try_from(text::width(label))
        .unwrap_or(u16::MAX)
        .saturating_add(7)
}

pub fn get_bar_area(area: Rect) -> Rect {
    area.inner(Margin::new(MARGIN, MARGIN))
}

pub fn settle(look: Look, bar_width: u16, faces: &[Face<'_>]) -> Look {
    let full: Vec<u16> = faces.iter().map(|face| width(face.label)).collect();
    let room = get_bar_area(Rect::new(0, 0, bar_width, u16::MAX)).width;
    Look {
        compact: if is_compact(look, room, &full) {
            Compact::Always
        } else {
            Compact::Never
        },
        ..look
    }
}

fn is_compact(look: Look, room: u16, full: &[u16]) -> bool {
    match look.compact {
        Compact::Always => true,
        Compact::Never => false,
        Compact::Auto => {
            full.iter()
                .fold(0u16, |used, &w| used.saturating_add(w).saturating_add(1))
                .saturating_sub(1)
                > room
        }
    }
}

pub fn get_bar_size(area: Rect, look: Look, faces: &[Face<'_>]) -> Size {
    let full: Vec<u16> = faces.iter().map(|face| width(face.label)).collect();
    if is_compact(look, area.width, &full) {
        Size::Compact
    } else {
        Size::Full
    }
}

/// Buttons flow left to right, wrapping to new rows; every row is left-aligned. Full size when
/// `look.compact` is `never`, or `auto` and they all fit on one line; compact (one row) otherwise.
/// One blank column between buttons, three (` · `) between plain compact ones. `None` for one
/// that does not fit in `area`.
pub fn place(area: Rect, look: Look, faces: &[Face<'_>]) -> Vec<Option<Rect>> {
    let full: Vec<u16> = faces.iter().map(|face| width(face.label)).collect();
    let size = get_bar_size(area, look, faces);
    match (size, look.style) {
        (Size::Compact, ButtonStyle::LeftBar | ButtonStyle::Outline) if !look.has_images() => {
            let widths: Vec<u16> = faces
                .iter()
                .map(|face| spans_width(&plain_spans(face, look, State::default())))
                .collect();
            flow(area, &widths, 1, 3)
        }
        _ => flow(area, &full, size.rows(), 1),
    }
}

pub fn place_icons(area: Rect, count: usize) -> Vec<Option<Rect>> {
    flow(area, &vec![ICON_WIDTH; count], Size::Icon.rows(), 1)
}

pub fn align_right(area: Rect, placed: &[Option<Rect>]) -> Vec<Option<Rect>> {
    placed
        .iter()
        .map(|rect| {
            rect.map(|r| {
                let end = placed
                    .iter()
                    .flatten()
                    .filter(|other| other.y == r.y)
                    .map(|other| other.right())
                    .max()
                    .unwrap_or(r.right());
                Rect {
                    x: r.x.saturating_add(area.right().saturating_sub(end)),
                    ..r
                }
            })
        })
        .collect()
}

fn flow(area: Rect, widths: &[u16], height: u16, gap: u16) -> Vec<Option<Rect>> {
    get_lines(area.width, widths, gap)
        .iter()
        .zip(widths)
        .scan((0u16, 0u16), |(current, x), (&line, &w)| {
            let left = if line == *current { *x } else { 0 };
            (*current, *x) = (line, left.saturating_add(w).saturating_add(gap));
            Some(Rect::new(
                area.x.saturating_add(left),
                area.y.saturating_add(line.saturating_mul(height)),
                w,
                height,
            ))
        })
        .map(|rect| {
            (rect.right() <= area.right() && rect.bottom() <= area.bottom()).then_some(rect)
        })
        .collect()
}

fn get_lines(width: u16, widths: &[u16], gap: u16) -> Vec<u16> {
    widths
        .iter()
        .scan((0u16, 0u16), |(line, used), &w| {
            let full_line = *used > 0 && used.saturating_add(w) > width;
            (*line, *used) = if full_line {
                (line.saturating_add(1), w.saturating_add(gap))
            } else {
                (*line, used.saturating_add(w).saturating_add(gap))
            };
            Some(*line)
        })
        .collect()
}

/// The rows a bar of these buttons reserves at this width, its margins included.
pub fn get_bar_height(width: u16, look: Look, faces: &[Face<'_>]) -> u16 {
    get_placed_height(&place(
        get_bar_area(Rect::new(0, 0, width, u16::MAX)),
        look,
        faces,
    ))
}

pub fn get_icon_bar_height(width: u16, count: usize) -> u16 {
    get_placed_height(&place_icons(
        get_bar_area(Rect::new(0, 0, width, u16::MAX)),
        count,
    ))
}

fn get_placed_height(placed: &[Option<Rect>]) -> u16 {
    placed
        .iter()
        .flatten()
        .map(|rect| rect.bottom().saturating_add(MARGIN))
        .max()
        .unwrap_or(0)
}

pub fn draw_separators(buf: &mut Buffer, look: Look, rects: &[Option<Rect>]) {
    rects
        .iter()
        .flatten()
        .zip(rects.iter().flatten().skip(1))
        .filter(|(left, right)| {
            look.style != ButtonStyle::TwoTone
                && !look.has_images()
                && left.height == 1
                && left.y == right.y
                && left.right().saturating_add(3) <= right.x
        })
        .for_each(|(left, _)| put(buf, left.right(), left.y, " · ", Theme::dim()));
}

pub fn draw(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look, size: Size, state: State) {
    let plain = matches!(look.style, ButtonStyle::LeftBar | ButtonStyle::Outline);
    let min_width = match size {
        Size::Icon => ICON_WIDTH,
        Size::Compact if plain => 0,
        Size::Full | Size::Compact => 8,
    };
    if area.is_empty() || area.width < min_width {
        return;
    }
    let area = Rect::new(area.x, area.y, area.width, size.rows());
    Clear.render(area, buf);
    match (size, look.style) {
        (Size::Icon, ButtonStyle::TwoTone) => draw_two_tone_icon(buf, area, face, look, state),
        (Size::Icon, ButtonStyle::LeftBar | ButtonStyle::Outline) => {
            centered(buf, area, &[(face.glyph(look), get_key_style(face, state))])
        }
        (Size::Compact, ButtonStyle::LeftBar | ButtonStyle::Outline) => {
            centered(buf, area, &plain_spans(face, look, state));
        }
        (_, ButtonStyle::TwoTone) => two_tone(buf, area, face, look, size, state),
        (_, ButtonStyle::LeftBar) => left_bar(buf, area, face, look, state),
        (_, ButtonStyle::Outline) => outline(buf, area, face, look, state),
        (_, ButtonStyle::Marker) => marker(buf, area, face, look, size, state),
    }
    clear_edge_backgrounds(buf, area);
}

pub fn paint(
    buf: &mut Buffer,
    area: Rect,
    face: &Face<'_>,
    look: Look,
    size: Size,
    state: State,
    images: Option<&mut Images>,
) {
    match images.filter(|_| look.has_images()) {
        Some(images) => images.draw(buf, area, face, look, size, state),
        None => draw(buf, area, face, look, size, state),
    }
}

fn plain_spans(face: &Face<'_>, look: Look, state: State) -> Vec<(String, Style)> {
    let key = get_key_style(face, state);
    let marks = if look.icons {
        vec![face.glyph(look), face.key()]
    } else {
        vec![face.glyph(look)]
    };
    marks
        .into_iter()
        .flat_map(|mark| [(mark, key), (" ".to_owned(), Style::new())])
        .chain([(face.label.to_owned(), label_style(state))])
        .collect()
}

fn get_key_style(face: &Face<'_>, state: State) -> Style {
    Style::new()
        .fg(key_color(face, state))
        .add_modifier(Modifier::BOLD)
}

fn spans_width(spans: &[(String, Style)]) -> u16 {
    u16::try_from(spans.iter().map(|(t, _)| text::width(t)).sum::<usize>()).unwrap_or(u16::MAX)
}

fn key_color(face: &Face<'_>, state: State) -> Color {
    if state.disabled {
        MUTED
    } else if state.hover || state.selected {
        WHITE
    } else {
        shade(face.kind.rgb, 1.6)
    }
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

pub(crate) fn scale((red, green, blue): (u8, u8, u8), factor: f32) -> (u8, u8, u8) {
    let channel = |value: u8| (f32::from(value) * factor).clamp(0.0, 255.0) as u8;
    (channel(red), channel(green), channel(blue))
}

fn shade(rgb: (u8, u8, u8), factor: f32) -> Color {
    let (red, green, blue) = scale(rgb, factor);
    Color::Rgb(red, green, blue)
}

fn mix((red, green, blue): (u8, u8, u8), target: (u8, u8, u8), amount: f32) -> (u8, u8, u8) {
    let channel = |from: u8, to: u8| {
        (f32::from(from) + (f32::from(to) - f32::from(from)) * amount).round() as u8
    };
    (
        channel(red, target.0),
        channel(green, target.1),
        channel(blue, target.2),
    )
}

pub(crate) fn lighten(rgb: (u8, u8, u8), amount: f32) -> (u8, u8, u8) {
    mix(rgb, WHITE_RGB, amount)
}

fn darken(rgb: (u8, u8, u8), amount: f32) -> (u8, u8, u8) {
    mix(rgb, BLACK, amount)
}

fn get_rng(face: &Face<'_>, variation: impl Hash) -> Rng {
    let mut hasher = DefaultHasher::new();
    (face.key, face.label, face.kind.rgb, variation).hash(&mut hasher);
    Rng::with_seed(hasher.finish())
}

fn put(buf: &mut Buffer, x: u16, y: u16, text: &str, style: Style) {
    buf.set_string(x, y, text, style);
}

fn fill(buf: &mut Buffer, area: Rect, style: Style) {
    buf.set_style(area, style);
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

/// Half-block caps above and below a one-row pill, so it reads as rounded (Johan's `pill_edges`).
fn pill_edges(buf: &mut Buffer, area: Rect, colors: &[Color]) {
    let last = colors.len().saturating_sub(1);
    colors.iter().enumerate().for_each(|(index, &color)| {
        let (top, bottom) = match index {
            0 => ("▗", "▝"),
            _ if index == last => ("▖", "▘"),
            _ => ("▄", "▀"),
        };
        let x = area.x + u16::try_from(index).unwrap_or(0);
        put(buf, x, area.y, top, Style::new().fg(color));
        put(buf, x, area.y + 2, bottom, Style::new().fg(color));
    });
}

fn get_segment(face: &Face<'_>, state: State) -> Color {
    shade(
        face.base(state),
        if state.pressed {
            0.8
        } else if state.selected {
            1.35
        } else {
            1.0
        },
    )
}

fn get_body(state: State) -> Color {
    if state.disabled {
        shade((50, 54, 64), 0.8)
    } else if state.pressed {
        Color::Rgb(40, 44, 52)
    } else if state.hover {
        Color::Rgb(70, 76, 90)
    } else {
        Color::Rgb(50, 54, 64)
    }
}

pub fn draw_field(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look) {
    if area.width < 4 || area.height == 0 {
        return;
    }
    let row = Rect::new(area.x, area.y, area.width, 1);
    Clear.render(row, buf);
    let key = Style::new()
        .fg(key_color(face, State::default()))
        .add_modifier(Modifier::BOLD);
    put(buf, area.x + 1, area.y, &face.glyph(look), key);
    put(
        buf,
        area.x + 3,
        area.y,
        face.label,
        label_style(State::default()),
    );
    if look.icons {
        put(buf, area.right() - 2, area.y, &face.key(), key);
    }
}

fn draw_two_tone_icon(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look, state: State) {
    let ink = if state.disabled { MUTED } else { WHITE };
    let style = Style::new()
        .bg(get_segment(face, state))
        .fg(ink)
        .add_modifier(Modifier::BOLD);
    fill(buf, area, style);
    centered(buf, area, &[(face.glyph(look), style)]);
}

fn two_tone(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look, size: Size, state: State) {
    let segment = get_segment(face, state);
    let body = get_body(state);
    let colors: Vec<Color> = (0..area.width)
        .map(|i| if i < 3 { segment } else { body })
        .collect();
    let (x, y, width) = (area.x, area.y + area.height / 2, area.width);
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
        put(
            buf,
            start + label_width + 1,
            y,
            &face.key(),
            Style::new()
                .fg(key_color(face, state))
                .bg(body)
                .add_modifier(Modifier::BOLD),
        );
    }
    if size == Size::Full {
        pill_edges(buf, area, &colors);
    }
}

fn left_bar(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look, state: State) {
    let frame = if state.disabled {
        shade(DISABLED, 1.0)
    } else if state.hover || state.selected || state.pressed {
        shade(face.kind.rgb, 1.25)
    } else {
        shade(GREY, 1.0)
    };
    rounded(buf, area, Style::new().fg(frame));
    let bar = shade(
        face.base(state),
        if state.pressed {
            0.8
        } else if state.selected {
            1.35
        } else {
            1.0
        },
    );
    ["▗", "▐", "▝"]
        .into_iter()
        .zip(area.y..)
        .for_each(|(symbol, y)| put(buf, area.x, y, symbol, Style::new().fg(bar)));
    let y = area.y + 1;
    let ink = if state.disabled { MUTED } else { WHITE };
    put(
        buf,
        area.x + 2,
        y,
        &face.glyph(look),
        Style::new().fg(ink).add_modifier(Modifier::BOLD),
    );
    let key = key_color(face, state);
    let label = (face.label.to_owned(), label_style(state));
    let spans = if look.icons {
        vec![
            label,
            (" ".to_owned(), Style::new()),
            (
                face.key(),
                Style::new().fg(key).add_modifier(Modifier::BOLD),
            ),
        ]
    } else {
        vec![label]
    };
    centered(
        buf,
        Rect::new(area.x + 4, y, area.width.saturating_sub(5), 1),
        &spans,
    );
}

fn outline(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look, state: State) {
    let filled = (state.hover || state.selected || state.pressed) && !state.disabled;
    let color = shade(face.base(state), 1.25);
    rounded(buf, area, Style::new().fg(color));
    let inside = Rect::new(area.x + 1, area.y + 1, area.width.saturating_sub(2), 1);
    if filled {
        let bg = if state.pressed {
            shade(face.kind.rgb, 0.8)
        } else {
            color
        };
        fill(buf, inside, Style::new().bg(bg));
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
    let label = if state.disabled {
        Style::new().fg(MUTED)
    } else if filled {
        Style::new().fg(WHITE).add_modifier(Modifier::BOLD)
    } else {
        Style::new()
    };
    centered(
        buf,
        inside,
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

fn marker(buf: &mut Buffer, area: Rect, face: &Face<'_>, look: Look, size: Size, state: State) {
    let mut rng = get_rng(face, ());
    let rgb = face.base(state);
    let bright = state.selected || (state.hover && !state.pressed);
    let edge = Style::new()
        .fg(if state.disabled {
            shade(DISABLED, 1.0)
        } else {
            shade(lighten(rgb, if bright { 0.5 } else { 0.3 }), 1.0)
        })
        .add_modifier(Modifier::BOLD);
    let (body, streak) = if state.pressed {
        (rgb, darken(rgb, 0.12))
    } else if state.hover {
        (darken(rgb, 0.3), lighten(rgb, 0.1))
    } else {
        (darken(rgb, 0.55), darken(rgb, 0.4))
    };
    if size == Size::Full {
        for y in [area.y, area.bottom() - 1] {
            put(
                buf,
                area.x,
                y,
                &get_marker_stroke(&mut rng, area.width),
                edge,
            );
        }
    }
    let y = area.y + area.height / 2;
    for x in area.x + 1..area.right() - 1 {
        buf[(x, y)].set_bg(shade(if rng.bool() { body } else { streak }, 1.0));
    }
    put(buf, area.x, y, "┃", edge);
    put(buf, area.right() - 1, y, "┃", edge);
    let ink = if state.disabled { MUTED } else { WHITE };
    let bold = Style::new().fg(ink).add_modifier(Modifier::BOLD);
    if size == Size::Icon {
        centered(buf, area, &[(face.glyph(look), bold)]);
        return;
    }
    put(buf, area.x + 2, y, &face.glyph(look), bold);
    let label = (
        face.label.to_owned(),
        if state.selected {
            bold.add_modifier(Modifier::UNDERLINED)
                .underline_color(CYAN)
        } else {
            bold
        },
    );
    let spans = if look.icons {
        vec![
            label,
            (" ".to_owned(), Style::new()),
            (
                face.key(),
                Style::new()
                    .fg(if state.disabled {
                        MUTED
                    } else {
                        shade(lighten(rgb, 0.6), 1.0)
                    })
                    .add_modifier(Modifier::BOLD),
            ),
        ]
    } else {
        vec![label]
    };
    centered(
        buf,
        Rect::new(area.x + 4, y, area.width.saturating_sub(5), 1),
        &spans,
    );
}

fn get_marker_stroke(rng: &mut Rng, width: u16) -> String {
    (0..width)
        .map(|column| {
            if column == 0 || column + 1 == width {
                MARKER_CORNERS[rng.usize(..MARKER_CORNERS.len())]
            } else {
                MARKER_STROKES[rng.usize(..MARKER_STROKES.len())]
            }
        })
        .collect()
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
    let shown: Vec<Face<'_>> = faces
        .iter()
        .map(|(key, label, kind)| Face {
            key,
            label,
            kind: Theme::button_kind(kind).unwrap_or(crate::theme::BUTTON_KINDS[0].1),
        })
        .collect();
    let captions: Vec<String> = ButtonStyle::ALL
        .into_iter()
        .enumerate()
        .map(|(row, style)| {
            let mark = if current == Some(style) {
                "  ← in use"
            } else {
                ""
            };
            format!("{} — {}: {}{mark}", row + 1, style.name(), style.caption())
        })
        .collect();
    let caption_width = captions
        .iter()
        .map(|caption| u16::try_from(text::width(caption)).unwrap_or(u16::MAX))
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let total = widths.iter().sum::<u16>() + widths.len() as u16 + 1;
    let height = 2 + ButtonStyle::ALL.len() as u16 * (HEIGHT + 3);
    let mut buf = Buffer::empty(Rect::new(0, 0, total.max(caption_width).max(80), height));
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
    for (row, (style, caption)) in ButtonStyle::ALL.into_iter().zip(&captions).enumerate() {
        let y = 2 + row as u16 * (HEIGHT + 3);
        put(&mut buf, 1, y + 1, caption, Theme::title());
        let look = Look {
            style,
            icons,
            compact: Compact::Always,
            images: false,
        };
        let mut x = 1;
        for (face, (w, state)) in shown.iter().zip(widths.iter().zip(State::NAMES)) {
            draw(
                &mut buf,
                Rect::new(x, y + 2, *w, HEIGHT),
                face,
                look,
                Size::Full,
                State::named(state),
            );
            x += w + 1;
        }
        let compact_area = Rect::new(1, y + 2 + HEIGHT, total, 1);
        let compact_size = get_bar_size(compact_area, look, &shown);
        let compact = place(compact_area, look, &shown);
        draw_separators(&mut buf, look, &compact);
        shown
            .iter()
            .zip(&compact)
            .zip(State::NAMES)
            .filter_map(|((face, rect), state)| rect.map(|rect| (face, rect, state)))
            .for_each(|(face, rect, state)| {
                draw(
                    &mut buf,
                    rect,
                    face,
                    look,
                    compact_size,
                    State::named(state),
                );
            });
    }
    buf
}

#[cfg(test)]
mod tests;
