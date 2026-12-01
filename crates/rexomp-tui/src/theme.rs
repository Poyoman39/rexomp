//! Theme tokens (§18.3): definitions name styles, never raw ANSI. Colors are the terminal's 16
//! named ones, so the dashboard follows the terminal's own palette (btop look).

use ratatui::style::{Color, Modifier, Style};

pub struct Theme;

impl Theme {
    /// Every token a definition may use.
    pub const TOKENS: [&'static str; 23] = [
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
        "dark-gray",
        "light-green",
        "light-yellow",
        "light-magenta",
        "light-cyan",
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
                    "dark-gray" => style.fg(Color::DarkGray),
                    "light-green" => style.fg(Color::LightGreen),
                    "light-yellow" => style.fg(Color::LightYellow),
                    "light-magenta" => style.fg(Color::LightMagenta),
                    "light-cyan" => style.fg(Color::LightCyan),
                    other if other.starts_with("bg:") => {
                        style.bg(Self::color(&other[3..]).ok_or_else(|| other.to_owned())?)
                    }
                    other if other.starts_with('#') => {
                        style.fg(Self::color(other).ok_or_else(|| other.to_owned())?)
                    }
                    other => return Err(other.to_owned()),
                })
            })
    }

    /// `#rrggbb` or a color token (`cyan`, `dark-gray`, …).
    fn color(spec: &str) -> Option<Color> {
        if let Some(hex) = spec.strip_prefix('#') {
            let channel = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
            return (hex.len() == 6)
                .then(|| Some(Color::Rgb(channel(0)?, channel(2)?, channel(4)?)))?;
        }
        Self::style(spec).ok().and_then(|style| style.fg)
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

    /// A button kind's icon and color, by name.
    pub fn button_kind(name: &str) -> Option<ButtonKind> {
        BUTTON_KINDS
            .iter()
            .find(|(kind, _)| *kind == name)
            .map(|(_, kind)| *kind)
    }
}

/// A button kind: its Nerd Font icon and its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonKind {
    pub icon: char,
    pub rgb: (u8, u8, u8),
}

/// Johan's rexomp 0.x palette (`src/button.rs`), plus `action` for buttons of no particular kind.
pub const BUTTON_KINDS: [(&str, ButtonKind); 13] = [
    (
        "action",
        ButtonKind {
            icon: '\u{f0e7}',
            rgb: (88, 88, 96),
        },
    ),
    (
        "editor",
        ButtonKind {
            icon: '\u{f0c36}',
            rgb: (34, 98, 214),
        },
    ),
    (
        "vscode",
        ButtonKind {
            icon: '\u{f0a1e}',
            rgb: (34, 98, 214),
        },
    ),
    (
        "ticket",
        ButtonKind {
            icon: '\u{e848}',
            rgb: (88, 88, 96),
        },
    ),
    (
        "browser",
        ButtonKind {
            icon: '\u{f03cc}',
            rgb: (88, 88, 96),
        },
    ),
    (
        "pr",
        ButtonKind {
            icon: '\u{f408}',
            rgb: (38, 134, 62),
        },
    ),
    (
        "tab",
        ButtonKind {
            icon: '\u{f04e9}',
            rgb: (110, 84, 196),
        },
    ),
    (
        "new",
        ButtonKind {
            icon: '\u{f0415}',
            rgb: (32, 128, 150),
        },
    ),
    (
        "remove",
        ButtonKind {
            icon: '\u{f01b4}',
            rgb: (184, 48, 48),
        },
    ),
    (
        "task",
        ButtonKind {
            icon: '\u{f040a}',
            rgb: (196, 124, 32),
        },
    ),
    (
        "start",
        ButtonKind {
            icon: '\u{f14de}',
            rgb: (150, 70, 172),
        },
    ),
    (
        "rebase",
        ButtonKind {
            icon: '\u{f419}',
            rgb: (190, 70, 120),
        },
    ),
    (
        "finish",
        ButtonKind {
            icon: '\u{f0211}',
            rgb: (36, 140, 110),
        },
    ),
];
