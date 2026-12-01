//! Theme tokens (§18.3): definitions name styles, never raw ANSI. Colors are the terminal's 16
//! named ones, so the dashboard follows the terminal's own palette (btop look).

use ratatui::style::{Color, Modifier, Style};

pub struct Theme;

impl Theme {
    /// Every token a definition may use.
    pub const TOKENS: [&'static str; 18] = [
        "default",
        "bold",
        "dim",
        "italic",
        "underline",
        "reverse",
        "red",
        "green",
        "yellow",
        "blue",
        "magenta",
        "cyan",
        "white",
        "gray",
        "warn",
        "error",
        "ok",
        "accent",
    ];

    /// `"bold green"`: space-separated tokens; `None` names the first unknown one.
    pub fn style(spec: &str) -> Result<Style, String> {
        spec.split_whitespace()
            .try_fold(Style::default(), |style, token| {
                Ok(match token {
                    "default" => style,
                    "bold" => style.add_modifier(Modifier::BOLD),
                    "dim" => style.add_modifier(Modifier::DIM),
                    "italic" => style.add_modifier(Modifier::ITALIC),
                    "underline" => style.add_modifier(Modifier::UNDERLINED),
                    "reverse" => style.add_modifier(Modifier::REVERSED),
                    "red" | "error" => style.fg(Color::Red),
                    "green" | "ok" => style.fg(Color::Green),
                    "yellow" | "warn" => style.fg(Color::Yellow),
                    "blue" => style.fg(Color::Blue),
                    "magenta" => style.fg(Color::Magenta),
                    "cyan" | "accent" => style.fg(Color::Cyan),
                    "white" => style.fg(Color::White),
                    "gray" => style.fg(Color::Gray),
                    other => return Err(other.to_owned()),
                })
            })
    }

    /// A style known to be valid (definitions are validated before use).
    pub fn get(spec: &str) -> Style {
        Self::style(spec).unwrap_or_default()
    }

    pub fn dim() -> Style {
        Style::default().add_modifier(Modifier::DIM)
    }

    pub fn title() -> Style {
        Style::default().add_modifier(Modifier::BOLD)
    }

    pub fn warn() -> Style {
        Style::default().fg(Color::Yellow)
    }

    pub fn key() -> Style {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    }

    /// A pill button: two-tone (key cap on accent) or outline (`ui.button_style`).
    pub fn button(outline: bool) -> (Style, Style) {
        if outline {
            (Theme::key(), Style::default())
        } else {
            (
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
                Style::default().fg(Color::White).bg(Color::DarkGray),
            )
        }
    }
}
