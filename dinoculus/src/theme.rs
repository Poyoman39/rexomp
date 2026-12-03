use gpui::{App, Global, WindowAppearance};

use crate::highlight::Token;

pub struct Palette {
    pub window: u32,
    pub card: u32,
    pub surface: u32,
    pub hover: u32,
    pub pill_selected: u32,
    pub pill_border: u32,
    pub pill_hover: u32,
    pub guide: u32,
    pub inset: u32,
    pub border: u32,
    pub border_muted: u32,
    pub text: u32,
    pub text_muted: u32,
    pub text_faint: u32,
    pub accent: u32,
    pub accent_subtle: u32,
    pub github_mark: u32,
    pub added_text: u32,
    pub removed_text: u32,
    pub violet_accent: u32,
    pub violet_tint: u32,
    pub green_accent: u32,
    pub green_tint: u32,
    pub button: u32,
    pub button_hover: u32,
    pub button_text: u32,
    pub button_divider: u32,
    pub added_line: u32,
    pub added_gutter: u32,
    pub removed_line: u32,
    pub removed_gutter: u32,
    pub hunk_line: u32,
    pub line_hover: u32,
    pub flash_line: u32,
    pub scroll_thumb: u32,
    pub transparent: u32,
    pub syntax_comment: u32,
    pub syntax_keyword: u32,
    pub syntax_string: u32,
    pub syntax_constant: u32,
    pub syntax_function: u32,
    pub syntax_type: u32,
    pub syntax_operator: u32,
}

pub const DARK: Palette = Palette {
    window: 0x1f1f22,
    card: 0x151517,
    surface: 0x1c1c1e,
    hover: 0x242428,
    pill_selected: 0x2f2f35,
    pill_border: 0x3a3a41,
    pill_hover: 0x29292d,
    guide: 0x2a2a2f,
    inset: 0x111113,
    border: 0x2c2c31,
    border_muted: 0x232327,
    text: 0xe4e4e7,
    text_muted: 0x8b8b92,
    text_faint: 0x5e5e66,
    accent: 0x6aa5f7,
    accent_subtle: 0x6aa5f72e,
    github_mark: 0xb48cf2,
    added_text: 0x5fbf73,
    removed_text: 0xe8746c,
    violet_accent: 0xa78bfa,
    violet_tint: 0xa78bfa29,
    green_accent: 0x5fbf73,
    green_tint: 0x5fbf7329,
    button: 0x2c2c2e,
    button_hover: 0x3a3a3c,
    button_text: 0xffffff,
    button_divider: 0x48484c,
    added_line: 0x2ea0431a,
    added_gutter: 0x2ea04314,
    removed_line: 0xe0504a1a,
    removed_gutter: 0xe0504a14,
    hunk_line: 0xffffff08,
    line_hover: 0xffffff0a,
    flash_line: 0xd6a23a40,
    scroll_thumb: 0xffffff38,
    transparent: 0x00000000,
    syntax_comment: 0x74747e,
    syntax_keyword: 0xc4a0f2,
    syntax_string: 0xa8d394,
    syntax_constant: 0xe8a878,
    syntax_function: 0x82b8f2,
    syntax_type: 0xe6c88a,
    syntax_operator: 0x86cccc,
};

pub const LIGHT: Palette = Palette {
    window: 0xececee,
    card: 0xffffff,
    surface: 0xf5f5f7,
    hover: 0xebebef,
    pill_selected: 0xe0e0e6,
    pill_border: 0xc9c9d0,
    pill_hover: 0xe8e8ec,
    guide: 0xdedee3,
    inset: 0xf0f0f3,
    border: 0xd9d9de,
    border_muted: 0xe5e5ea,
    text: 0x1d1d1f,
    text_muted: 0x6e6e73,
    text_faint: 0x9a9aa0,
    accent: 0x2f6fde,
    accent_subtle: 0x2f6fde24,
    github_mark: 0x8250df,
    added_text: 0x1a7f37,
    removed_text: 0xcf222e,
    violet_accent: 0x7c5cd6,
    violet_tint: 0x7c5cd61f,
    green_accent: 0x1a7f37,
    green_tint: 0x1a7f371f,
    button: 0xe5e5ea,
    button_hover: 0xd8d8de,
    button_text: 0x1d1d1f,
    button_divider: 0xc7c7cc,
    added_line: 0x2da44e1c,
    added_gutter: 0x2da44e14,
    removed_line: 0xcf222e14,
    removed_gutter: 0xcf222e0e,
    hunk_line: 0x0000000a,
    line_hover: 0x0000000a,
    flash_line: 0xd6a23a40,
    scroll_thumb: 0x00000040,
    transparent: 0x00000000,
    syntax_comment: 0x8a8a92,
    syntax_keyword: 0x8239c9,
    syntax_string: 0x22863a,
    syntax_constant: 0xb35900,
    syntax_function: 0x0b5fc9,
    syntax_type: 0x9a6700,
    syntax_operator: 0x1b7c83,
};

pub const CARD_RADIUS: f32 = 10.;
pub const GAP: f32 = 8.;
pub const TITLEBAR_HEIGHT: f32 = 38.;
pub const TRAFFIC_LIGHTS_WIDTH: f32 = 76.;

pub const MONO_FONT: &str = "Menlo";

struct ActivePalette(&'static Palette);

impl Global for ActivePalette {}

impl Palette {
    pub fn color_of(&self, token: Token) -> u32 {
        match token {
            Token::Comment => self.syntax_comment,
            Token::Keyword => self.syntax_keyword,
            Token::String => self.syntax_string,
            Token::Constant => self.syntax_constant,
            Token::Function => self.syntax_function,
            Token::Type => self.syntax_type,
            Token::Operator => self.syntax_operator,
        }
    }
}

pub fn apply_appearance(appearance: WindowAppearance, cx: &mut App) {
    cx.set_global(ActivePalette(match appearance {
        WindowAppearance::Light | WindowAppearance::VibrantLight => &LIGHT,
        WindowAppearance::Dark | WindowAppearance::VibrantDark => &DARK,
    }));
}

pub fn active(cx: &App) -> &'static Palette {
    cx.try_global::<ActivePalette>()
        .map_or(&DARK, |palette| palette.0)
}
