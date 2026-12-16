//! Theme tokens (§18.3): definitions name styles, never raw ANSI. Colors are the terminal's 16
//! named ones, so the dashboard follows the terminal's own palette (btop look).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::button;
use ratatui::style::{Color, Modifier, Style};
use rexomp_config::{COLOR_THEMES, PANEL_COLORS};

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
                    other if Self::named(other).is_some() => {
                        style.fg(Self::named(other).unwrap_or_default())
                    }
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
        Self::get(Self::preset().dim)
    }

    pub fn border() -> Style {
        Self::get(Self::preset().border)
    }

    pub fn title() -> Style {
        Self::get(Self::preset().title)
    }

    pub fn panel_title() -> Style {
        Self::get(Self::preset().panel_title)
    }

    pub fn section_title() -> Style {
        Self::get(Self::preset().section_title)
    }

    pub fn warn() -> Style {
        Self::get("yellow")
    }

    pub fn key() -> Style {
        Self::get("bold cyan")
    }

    pub fn preset() -> &'static Preset {
        &PRESETS[ACTIVE_PRESET.load(Ordering::Relaxed)]
    }

    pub fn set_preset(index: usize) {
        ACTIVE_PRESET.store(index.min(PRESETS.len() - 1), Ordering::Relaxed);
    }

    pub fn apply_config(color_theme: Option<&str>, panel_colors: Option<&str>) {
        Self::set_preset(get_preset_index(color_theme));
        Self::set_rainbow(panel_colors == Some(PANEL_COLORS[1]));
    }

    pub fn panel_border(index: usize) -> Style {
        let rainbow = Self::preset().rainbow;
        if Self::has_rainbow() && !rainbow.is_empty() {
            Self::get(rainbow[index % rainbow.len()])
        } else {
            Self::border()
        }
    }

    pub fn has_rainbow() -> bool {
        RAINBOW.load(Ordering::Relaxed)
    }

    pub fn set_rainbow(rainbow: bool) {
        RAINBOW.store(rainbow, Ordering::Relaxed);
    }

    fn named(token: &str) -> Option<Color> {
        get_named_color(Self::preset(), token)
    }

    /// A button kind's icon and color, by name.
    pub fn button_kind(name: &str) -> Option<ButtonKind> {
        build_button_kind(Self::preset(), name)
    }
}

fn get_named_color(preset: &Preset, token: &str) -> Option<Color> {
    let token = match token {
        "error" => "red",
        "ok" => "green",
        "warn" => "yellow",
        "accent" => "cyan",
        other => other,
    };
    COLOR_TOKENS
        .iter()
        .position(|name| *name == token)
        .map(|index| preset.colors[index])
}

pub(crate) fn build_button_kind(preset: &Preset, name: &str) -> Option<ButtonKind> {
    BUTTON_KINDS
        .iter()
        .find(|(kind, _)| *kind == name)
        .map(|(kind, button)| {
            let rgb = match get_kind_color(preset, kind) {
                Some(Color::Rgb(red, green, blue)) => (red, green, blue),
                _ => button.rgb,
            };
            ButtonKind {
                rgb: to_readable_kind_rgb(rgb),
                ..*button
            }
        })
}

fn get_kind_color(preset: &Preset, kind: &str) -> Option<Color> {
    KIND_TOKENS
        .iter()
        .find(|(name, _)| *name == kind)
        .and_then(|(_, token)| get_named_color(preset, token))
}

pub(crate) const MIN_INK_CONTRAST: f32 = 3.0;

fn to_readable_kind_rgb(rgb: (u8, u8, u8)) -> (u8, u8, u8) {
    (0..=100u8)
        .map(|step| button::scale(rgb, 1.0 - f32::from(step) / 100.0))
        .find(|darker| has_readable_ink(*darker))
        .unwrap_or((0, 0, 0))
}

fn has_readable_ink(rgb: (u8, u8, u8)) -> bool {
    get_drawn_blocks(rgb)
        .iter()
        .all(|block| get_contrast(button::WHITE_INK, *block) >= MIN_INK_CONTRAST)
}

pub(crate) fn get_drawn_blocks(rgb: (u8, u8, u8)) -> [(u8, u8, u8); 4] {
    [
        rgb,
        button::scale(rgb, 1.35),
        button::scale(rgb, 1.25),
        button::lighten(rgb, 0.12),
    ]
}

pub(crate) fn get_contrast(first: (u8, u8, u8), second: (u8, u8, u8)) -> f32 {
    let (first_luminance, second_luminance) = (get_luminance(first), get_luminance(second));
    (first_luminance.max(second_luminance) + 0.05) / (first_luminance.min(second_luminance) + 0.05)
}

fn get_luminance((red, green, blue): (u8, u8, u8)) -> f32 {
    let linear = |channel: u8| {
        let value = f32::from(channel) / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
}

const COLOR_TOKENS: [&str; 13] = [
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
];

const KIND_TOKENS: [(&str, &str); 16] = [
    ("action", "dark-gray"),
    ("editor", "blue"),
    ("vscode", "blue"),
    ("ticket", "dark-gray"),
    ("browser", "dark-gray"),
    ("pr", "green"),
    ("review", "light-cyan"),
    ("tab", "magenta"),
    ("new", "cyan"),
    ("trigger", "light-magenta"),
    ("remove", "red"),
    ("task", "yellow"),
    ("start", "light-magenta"),
    ("rebase", "light-yellow"),
    ("finish", "light-green"),
    ("close", "dark-gray"),
];

static ACTIVE_PRESET: AtomicUsize = AtomicUsize::new(0);

static RAINBOW: AtomicBool = AtomicBool::new(false);

pub struct Preset {
    pub colors: [Color; 13],
    pub dim: &'static str,
    pub border: &'static str,
    pub title: &'static str,
    pub panel_title: &'static str,
    pub section_title: &'static str,
    pub rainbow: &'static [&'static str],
}

const NAMED_COLORS: [Color; 13] = [
    Color::Red,
    Color::Green,
    Color::Yellow,
    Color::Blue,
    Color::Magenta,
    Color::Cyan,
    Color::White,
    Color::Gray,
    Color::DarkGray,
    Color::LightGreen,
    Color::LightYellow,
    Color::LightMagenta,
    Color::LightCyan,
];

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub fn get_preset_index(name: Option<&str>) -> usize {
    name.and_then(|name| COLOR_THEMES.iter().position(|theme| *theme == name))
        .unwrap_or(0)
}

pub const PRESETS: [Preset; COLOR_THEMES.len()] = [
    Preset {
        colors: NAMED_COLORS,
        dim: "dim",
        border: "dim",
        title: "bold",
        panel_title: "bold cyan",
        section_title: "bold light-magenta",
        rainbow: &["cyan", "magenta", "green", "yellow", "blue", "red"],
    },
    Preset {
        colors: NAMED_COLORS,
        dim: "dim",
        border: "cyan",
        title: "bold light-magenta",
        panel_title: "bold light-magenta",
        section_title: "bold yellow",
        rainbow: &["cyan", "light-magenta", "yellow", "light-green"],
    },
    Preset {
        colors: [
            rgb(0xf7768e),
            rgb(0x9ece6a),
            rgb(0xe0af68),
            rgb(0x7aa2f7),
            rgb(0xbb9af7),
            rgb(0x7dcfff),
            rgb(0xc0caf5),
            rgb(0xa9b1d6),
            rgb(0x565f89),
            rgb(0x73daca),
            rgb(0xff9e64),
            rgb(0x9d7cd8),
            rgb(0xb4f9f8),
        ],
        dim: "dark-gray",
        border: "#3b4261",
        title: "bold white",
        panel_title: "bold blue",
        section_title: "bold magenta",
        rainbow: &["blue", "magenta", "cyan", "green", "light-yellow", "red"],
    },
    Preset {
        colors: [
            rgb(0xf38ba8),
            rgb(0xa6e3a1),
            rgb(0xf9e2af),
            rgb(0x89b4fa),
            rgb(0xcba6f7),
            rgb(0x89dceb),
            rgb(0xcdd6f4),
            rgb(0xbac2de),
            rgb(0x6c7086),
            rgb(0x94e2d5),
            rgb(0xfab387),
            rgb(0xf5c2e7),
            rgb(0x74c7ec),
        ],
        dim: "dark-gray",
        border: "#45475a",
        title: "bold white",
        panel_title: "bold magenta",
        section_title: "bold light-magenta",
        rainbow: &[
            "magenta",
            "blue",
            "green",
            "light-yellow",
            "light-magenta",
            "cyan",
        ],
    },
    Preset {
        colors: [
            rgb(0xfb4934),
            rgb(0xb8bb26),
            rgb(0xfabd2f),
            rgb(0x83a598),
            rgb(0xd3869b),
            rgb(0x8ec07c),
            rgb(0xebdbb2),
            rgb(0xa89984),
            rgb(0x665c54),
            rgb(0x98971a),
            rgb(0xfe8019),
            rgb(0xb16286),
            rgb(0x689d6a),
        ],
        dim: "dark-gray",
        border: "#504945",
        title: "bold white",
        panel_title: "bold yellow",
        section_title: "bold light-yellow",
        rainbow: &["yellow", "green", "cyan", "blue", "magenta", "light-yellow"],
    },
    Preset {
        colors: [
            rgb(0xbf616a),
            rgb(0xa3be8c),
            rgb(0xebcb8b),
            rgb(0x81a1c1),
            rgb(0xb48ead),
            rgb(0x88c0d0),
            rgb(0xeceff4),
            rgb(0xd8dee9),
            rgb(0x4c566a),
            rgb(0x8fbcbb),
            rgb(0xd08770),
            rgb(0xb48ead),
            rgb(0x5e81ac),
        ],
        dim: "dark-gray",
        border: "#434c5e",
        title: "bold white",
        panel_title: "bold cyan",
        section_title: "bold blue",
        rainbow: &["cyan", "blue", "light-green", "magenta", "yellow"],
    },
    Preset {
        colors: [
            rgb(0xeeeeee),
            rgb(0xbcbcbc),
            rgb(0xdadada),
            rgb(0x9e9e9e),
            rgb(0xb2b2b2),
            rgb(0x5fafd7),
            rgb(0xeeeeee),
            rgb(0xa8a8a8),
            rgb(0x626262),
            rgb(0xc6c6c6),
            rgb(0xe4e4e4),
            rgb(0x5fafd7),
            rgb(0x8a8a8a),
        ],
        dim: "dark-gray",
        border: "#444444",
        title: "bold white",
        panel_title: "bold cyan",
        section_title: "bold white",
        rainbow: &["cyan", "white", "gray", "light-cyan"],
    },
    Preset {
        colors: [
            rgb(0xccffcc),
            rgb(0x33ff33),
            rgb(0x99ff66),
            rgb(0x22aa44),
            rgb(0x66cc66),
            rgb(0x33ff99),
            rgb(0xb3ffb3),
            rgb(0x2fbf4f),
            rgb(0x1a6b2a),
            rgb(0x66ff66),
            rgb(0xccff99),
            rgb(0x99ff99),
            rgb(0x80ffb0),
        ],
        dim: "dark-gray",
        border: "#1a6b2a",
        title: "bold light-green",
        panel_title: "bold green",
        section_title: "bold light-green",
        rainbow: &["green", "light-green", "cyan", "blue"],
    },
    Preset {
        colors: [
            rgb(0xd64848),
            rgb(0xb5bd68),
            rgb(0xf0c674),
            rgb(0x81a2be),
            rgb(0xaaa0eb),
            rgb(0xb5bd68),
            rgb(0xfff6dc),
            rgb(0xb0bed6),
            rgb(0x5c5f77),
            rgb(0xcdd68a),
            rgb(0xf0c674),
            rgb(0xaaa0eb),
            rgb(0x8abeb7),
        ],
        dim: "dark-gray",
        border: "#5a5478",
        title: "bold green",
        panel_title: "bold green",
        section_title: "bold light-magenta",
        rainbow: &["green", "light-magenta", "yellow", "light-cyan"],
    },
    Preset {
        colors: [
            rgb(0xdc322f),
            rgb(0x859900),
            rgb(0xb58900),
            rgb(0x268bd2),
            rgb(0xd33682),
            rgb(0x2aa198),
            rgb(0x073642),
            rgb(0x586e75),
            rgb(0x93a1a1),
            rgb(0x859900),
            rgb(0xcb4b16),
            rgb(0x6c71c4),
            rgb(0x2aa198),
        ],
        dim: "dark-gray",
        border: "#93a1a1",
        title: "bold white",
        panel_title: "bold blue",
        section_title: "bold light-magenta",
        rainbow: &["blue", "magenta", "cyan", "green", "light-yellow", "red"],
    },
];

/// A button kind: its Nerd Font icon and its color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ButtonKind {
    pub icon: char,
    pub rgb: (u8, u8, u8),
}

/// The button palette, plus `action` for buttons of no particular kind.
pub const BUTTON_KINDS: [(&str, ButtonKind); 16] = [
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
        "review",
        ButtonKind {
            icon: '\u{f0208}',
            rgb: (32, 150, 180),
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
        "trigger",
        ButtonKind {
            icon: '\u{f0415}',
            rgb: (150, 70, 172),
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
    (
        "close",
        ButtonKind {
            icon: '\u{f0156}',
            rgb: (88, 88, 96),
        },
    ),
];
