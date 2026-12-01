use crate::config;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Paragraph, Widget};
use std::io::{self, Write};

const CYAN: Color = Color::Rgb(86, 196, 220);
const WHITE: Color = Color::Rgb(236, 238, 242);
const WIDTH: u16 = 18;
pub const HEIGHT: u16 = 3;

#[derive(Clone, Copy)]
pub enum Kind {
    Editor,
    VsCode,
    Ticket,
    Pr,
    Tab,
    New,
    Remove,
    Task,
    Browser,
    Start,
    Rebase,
    Finish,
}

impl Kind {
    fn icon(self) -> char {
        match self {
            Kind::Editor => '\u{f0c36}',
            Kind::VsCode => '\u{f0a1e}',
            Kind::Ticket => '\u{e848}',
            Kind::Pr => '\u{f408}',
            Kind::Tab => '\u{f04e9}',
            Kind::New => '\u{f0415}',
            Kind::Remove => '\u{f01b4}',
            Kind::Task => '\u{f040a}',
            Kind::Browser => '\u{f03cc}',
            Kind::Start => '\u{f14de}',
            Kind::Rebase => '\u{f419}',
            Kind::Finish => '\u{f0211}',
        }
    }

    fn color(self) -> (u8, u8, u8) {
        match self {
            Kind::Editor | Kind::VsCode => (34, 98, 214),
            Kind::Ticket | Kind::Browser => (88, 88, 96),
            Kind::Pr => (38, 134, 62),
            Kind::Tab => (110, 84, 196),
            Kind::New => (32, 128, 150),
            Kind::Remove => (184, 48, 48),
            Kind::Task => (196, 124, 32),
            Kind::Start => (150, 70, 172),
            Kind::Rebase => (190, 70, 120),
            Kind::Finish => (36, 140, 110),
        }
    }
}

pub struct Button {
    pub key: KeyCode,
    pub label: String,
    pub kind: Kind,
}

impl Button {
    pub fn new(key: KeyCode, label: &str, kind: Kind) -> Button {
        Button {
            key,
            label: label.to_owned(),
            kind,
        }
    }

    fn key(&self) -> String {
        match self.key {
            KeyCode::Enter => "⏎".to_owned(),
            KeyCode::Char(character) => character.to_string(),
            _ => String::new(),
        }
    }

    fn width(&self) -> u16 {
        let label = u16::try_from(self.label.chars().count()).unwrap_or(u16::MAX);
        WIDTH.max(label.saturating_add(7))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    TwoTone,
    Outline,
}

#[derive(Clone, Copy)]
pub struct Theme {
    look: Look,
    icons: bool,
}

impl Theme {
    pub fn from_config(ui: Option<&config::Ui>) -> (Theme, Option<String>) {
        let name = ui.and_then(|ui| ui.button_style.as_deref());
        let look = match name {
            None | Some("two-tone") => Some(Look::TwoTone),
            Some("outline") => Some(Look::Outline),
            Some(_) => None,
        };
        (
            Theme {
                look: look.unwrap_or(Look::TwoTone),
                icons: ui.and_then(|ui| ui.icons).unwrap_or(true),
            },
            name.filter(|_| look.is_none()).map(|name| {
                format!("Unknown button_style \"{name}\": using two-tone (or set \"outline\")")
            }),
        )
    }

    pub fn icons(self) -> bool {
        self.icons
    }
}

fn shade((red, green, blue): (u8, u8, u8), factor: f32) -> Color {
    let scale = |channel: u8| (f32::from(channel) * factor).clamp(0.0, 255.0) as u8;
    Color::Rgb(scale(red), scale(green), scale(blue))
}

fn pill_edges(buffer: &mut Buffer, area: Rect, colors: &[Color]) {
    let last = colors.len().saturating_sub(1);
    colors.iter().enumerate().for_each(|(index, &color)| {
        let (top, bottom) = match index {
            0 => ("▗", "▝"),
            _ if index == last => ("▖", "▘"),
            _ => ("▄", "▀"),
        };
        let x = area.x + u16::try_from(index).unwrap_or(0);
        buffer.set_string(x, area.y, top, Style::new().fg(color));
        buffer.set_string(x, area.y + 2, bottom, Style::new().fg(color));
    });
}

fn glyph(button: &Button, theme: Theme) -> String {
    if theme.icons {
        button.kind.icon().to_string()
    } else {
        button.key()
    }
}

#[derive(Clone, Copy)]
struct State {
    hover: bool,
    selected: bool,
}

fn two_tone(buffer: &mut Buffer, button: &Button, area: Rect, theme: Theme, state: State) {
    let segment = shade(button.kind.color(), if state.selected { 1.35 } else { 1.0 });
    let body = if state.hover {
        Color::Rgb(70, 76, 90)
    } else {
        Color::Rgb(50, 54, 64)
    };
    let colors: Vec<Color> = (0..area.width)
        .map(|index| if index < 3 { segment } else { body })
        .collect();
    pill_edges(buffer, area, &colors);
    let (x, y, width) = (area.x, area.y + 1, area.width);
    buffer.set_string(
        x,
        y,
        format!(" {} ", glyph(button, theme)),
        Style::new().bg(segment).fg(WHITE).bold(),
    );
    buffer.set_style(
        Rect::new(x + 3, y, width - 3, 1),
        Style::new().bg(body).fg(WHITE),
    );
    let label_width = u16::try_from(button.label.chars().count()).unwrap_or(u16::MAX);
    let group = label_width + if theme.icons { 2 } else { 0 };
    let start = x + 3 + (width - 3).saturating_sub(group) / 2;
    let label = Style::new().bg(body).fg(WHITE).bold();
    let label = if state.selected {
        label.underlined().underline_color(CYAN)
    } else {
        label
    };
    buffer.set_string(start, y, &button.label, label);
    if theme.icons {
        let cap = if state.hover || state.selected {
            Style::new().fg(WHITE).bg(body)
        } else {
            Style::new().fg(shade(button.kind.color(), 1.6)).bg(body)
        };
        buffer.set_string(start + label_width + 1, y, button.key(), cap.bold());
    }
}

fn outline(buffer: &mut Buffer, button: &Button, area: Rect, theme: Theme, state: State) {
    let hover = state.hover || state.selected;
    let color = shade(button.kind.color(), 1.25);
    let border = Style::new().fg(color);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border);
    if hover {
        buffer.set_style(block.inner(area), Style::new().bg(color));
    }
    let block = if theme.icons {
        let cap = Span::styled(
            format!(" {} ", button.key()),
            Style::new().fg(if hover { WHITE } else { color }).bold(),
        );
        block.title_top(Line::from(vec![cap, Span::styled("─", border)]).right_aligned())
    } else {
        block
    };
    let icon = Span::raw(glyph(button, theme))
        .fg(if hover { WHITE } else { color })
        .bold();
    let label = if hover {
        Span::raw(button.label.clone()).fg(WHITE).bold()
    } else {
        Span::raw(button.label.clone())
    };
    Paragraph::new(Line::from(vec![icon, "  ".into(), label]))
        .centered()
        .block(block)
        .render(area, buffer);
}

fn shrink(area: Rect) -> Rect {
    Rect::new(
        area.x + 1,
        area.y,
        area.width.saturating_sub(2),
        area.height,
    )
}

fn place(inner: Rect, buttons: &[Button]) -> impl Iterator<Item = (Rect, &Button)> {
    buttons
        .iter()
        .scan((inner.x, inner.y), move |(x, y), button| {
            let wraps = *x > inner.x && x.saturating_add(button.width()) > inner.right();
            let (left, top) = if wraps {
                (inner.x, y.saturating_add(HEIGHT))
            } else {
                (*x, *y)
            };
            *x = left.saturating_add(button.width() + 1);
            *y = top;
            Some((Rect::new(left, top, button.width(), HEIGHT), button))
        })
}

pub fn height(width: u16, buttons: &[Button]) -> u16 {
    place(shrink(Rect::new(0, 0, width, u16::MAX)), buttons)
        .last()
        .map_or(0, |(rect, _)| rect.bottom())
}

pub fn row(
    frame: &mut Frame,
    area: Rect,
    buttons: &[Button],
    theme: Theme,
    hover: Option<Position>,
    selected: Option<usize>,
) -> Vec<(Rect, KeyCode)> {
    let inner = shrink(area);
    place(inner, buttons)
        .filter(|(rect, _)| {
            inner.contains(Position::new(rect.right().saturating_sub(1), rect.y))
                && rect.bottom() <= inner.bottom()
        })
        .enumerate()
        .map(|(index, (rect, button))| {
            let state = State {
                hover: hover.is_some_and(|at| rect.contains(at)),
                selected: selected == Some(index),
            };
            match theme.look {
                Look::TwoTone => two_tone(frame.buffer_mut(), button, rect, theme, state),
                Look::Outline => outline(frame.buffer_mut(), button, rect, theme, state),
            }
            (rect, button.key)
        })
        .collect()
}

pub fn pointer(over: bool) {
    let shape = if over { "pointer" } else { "default" };
    let _ = write!(io::stdout(), "\x1b]22;{shape}\x07");
    let _ = io::stdout().flush();
}
