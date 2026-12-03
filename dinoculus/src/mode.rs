use serde::Deserialize;

use crate::theme::Palette;

#[derive(Debug, PartialEq, Deserialize)]
pub struct Mode {
    pub label: String,
    pub accent: String,
    pub empty_hint: String,
    pub submit_label: String,
    #[serde(default)]
    pub events: Vec<String>,
}

pub struct ModeColors {
    pub accent: u32,
    pub tint: u32,
}

impl Mode {
    pub fn colors(&self, palette: &Palette) -> ModeColors {
        match self.accent.as_str() {
            "green" => ModeColors {
                accent: palette.green_accent,
                tint: palette.green_tint,
            },
            _ => ModeColors {
                accent: palette.violet_accent,
                tint: palette.violet_tint,
            },
        }
    }
}

pub fn describe_event(event: &str) -> &str {
    match event {
        "COMMENT" => "Comment",
        "REQUEST_CHANGES" => "Request changes",
        other => other,
    }
}
