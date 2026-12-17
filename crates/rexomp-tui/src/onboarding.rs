use std::io;
use std::sync::mpsc::Receiver;

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{DisableMouseCapture, EnableMouseCapture, KeyCode};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::layout::Rect;
use semver::Version;

use crate::button::images::Images;
use crate::button::{ButtonStyle, Look};
use crate::dashboard::Dashboard;
use crate::shell::{drain_events, show_pointer};
use crate::templates::{PanelTemplate, TEMPLATES};
use crate::theme::Theme;
use rexomp_config::COLOR_THEMES;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    pub path: String,
    pub since: String,
    pub simple: bool,
    pub choice: SettingChoice,
    pub current: Option<String>,
    pub detected: Option<String>,
    pub description: String,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingChoice {
    Text,
    Bool,
    Enum(Vec<String>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Feature {
    pub kind: &'static str,
    pub name: String,
    pub since: String,
    pub description: String,
}

pub trait OnboardingHost {
    fn set(&mut self, path: &str, raw: &str) -> Result<String, String>;
    fn apply_templates(&mut self, names: &[&str]) -> Receiver<Result<String, String>>;
    fn open_config(&mut self) -> Result<String, String>;
    fn open_defaults(&mut self) -> Result<String, String>;
    fn open_setup(&mut self) -> Result<String, String>;
    fn mark_done(&mut self, step: &str);
    fn finish(&mut self);
}

pub struct OnboardingInput {
    pub settings: Vec<Setting>,
    pub templates: Vec<&'static PanelTemplate>,
    pub done: Vec<String>,
    pub installed: Vec<String>,
    pub seen: Option<String>,
    pub current: String,
    pub look: Look,
    pub step: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Finished,
    Skipped,
    Later,
}

pub fn is_new(since: &str, seen: Option<&str>, current: &str) -> bool {
    seen.and_then(|seen| Version::parse(seen).ok())
        .zip(Version::parse(current).ok())
        .zip(Version::parse(since).ok())
        .is_some_and(|((seen, current), since)| since > seen && since <= current)
}

pub fn get_new_features(
    seen: &str,
    current: &str,
    keys: &[(String, String, String)],
) -> Vec<Feature> {
    keys.iter()
        .filter(|(_, since, _)| is_new(since, Some(seen), current))
        .map(|(path, since, description)| Feature {
            kind: "setting",
            name: path.clone(),
            since: since.clone(),
            description: description.clone(),
        })
        .chain(
            TEMPLATES
                .iter()
                .filter(|template| is_new(template.since, Some(seen), current))
                .map(|template| Feature {
                    kind: "template",
                    name: template.name.to_owned(),
                    since: template.since.to_owned(),
                    description: template.description.to_owned(),
                }),
        )
        .collect()
}

pub fn run(input: OnboardingInput, host: &mut dyn OnboardingHost) -> io::Result<Outcome> {
    let mut wizard = Wizard::new(input);
    if wizard.is_over() {
        host.finish();
        return Ok(Outcome::Finished);
    }
    wizard.images = Images::detect();
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout))?;
    terminal.hide_cursor()?;
    let result = wizard.run(&mut terminal, host);
    if let Some(images) = wizard.images.as_mut() {
        images.clear();
        let _ = images.flush();
    }
    Theme::set_preset(wizard.saved_preset);
    let _ = show_pointer(false);
    let _ = execute!(
        terminal.backend_mut(),
        DisableMouseCapture,
        LeaveAlternateScreen
    );
    drain_events();
    let _ = terminal.show_cursor();
    let _ = disable_raw_mode();
    result
}

struct Step {
    name: &'static str,
    title: &'static str,
    footer: fn(&Wizard) -> &'static str,
    rows: fn(&Wizard) -> usize,
    press: fn(&mut Wizard, KeyCode, &mut dyn OnboardingHost) -> Option<Outcome>,
    next: fn(&mut Wizard, &mut dyn OnboardingHost) -> Option<Outcome>,
    continue_row: fn(&Wizard) -> Option<usize>,
    start: fn(&Wizard) -> usize,
    draw: fn(&mut Wizard, Rect, &mut Buffer, u64),
}

const STEPS: [Step; 3] = [
    Step {
        name: "settings",
        title: "Settings",
        footer: |wizard| {
            if wizard.advanced {
                ADVANCED_FOOTER
            } else {
                SIMPLE_FOOTER
            }
        },
        rows: |wizard| wizard.get_shown_settings().len() + usize::from(!wizard.settings.is_empty()),
        press: Wizard::press_settings,
        next: Wizard::advance,
        continue_row: |wizard| Some(wizard.get_shown_settings().len()),
        start: |_| 0,
        draw: Wizard::draw_settings,
    },
    Step {
        name: "templates",
        title: "Dashboard templates",
        footer: |_| "↑↓ move · ␣ pick · ⏎ apply · ←→ step · s skip all · q later",
        rows: |wizard| wizard.templates.len(),
        press: Wizard::press_templates,
        next: Wizard::apply_templates,
        continue_row: |_| None,
        start: |_| 0,
        draw: Wizard::draw_templates,
    },
    Step {
        name: "theme",
        title: "Color theme",
        footer: |_| "↑↓ move · ␣ ⏎ select · ←→ step · s skip all · q later",
        rows: |wizard| {
            if wizard.theme_settings.is_empty() {
                0
            } else {
                CONTINUE_ROW + 1
            }
        },
        press: Wizard::press_theme,
        next: Wizard::save_theme,
        continue_row: |_| Some(CONTINUE_ROW),
        start: |wizard| wizard.saved_preset,
        draw: Wizard::draw_theme,
    },
];

const INPUT_FOOTER: &str = "⏎ confirm · esc cancel";

const SIMPLE_FOOTER: &str = "↑↓ move · ⏎ change · a advanced · c config · d defaults · i agent · ←→ step · s skip all · q later";

const ADVANCED_FOOTER: &str = "↑↓ move · ⏎ change · a simple · c config · d defaults · i agent · ←→ step · s skip all · q later";

const CONTINUE: &str = "Continue";

const FINISH: &str = "Save and finish";

const TRACK_TITLE: &str = " rexomp setup";

const TRACK_SEPARATOR: &str = " › ";

const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

const SPINNER_TICK_MS: u64 = 80;

const APPLYING: &str = "Pistache is applying templates: checking dashboard sources…";

const SETTINGS_BUTTONS: [(&str, &str, Action); 2] = [
    ("c", "Open config", Action::OpenConfig),
    ("d", "Open defaults", Action::OpenDefaults),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Continue,
    OpenConfig,
    OpenDefaults,
    OpenSetup,
    Show(usize),
    Row(usize),
}

const THEME_KEYS: [&str; 3] = ["ui.color_theme", "ui.button_style", "ui.button_images"];

const STYLE_ROW: usize = COLOR_THEMES.len();

const IMAGES_ROW: usize = STYLE_ROW + ButtonStyle::ALL.len();

const IMAGE_CHOICES: [(bool, &str); 2] = [(true, "image"), (false, "text")];

const CONTINUE_ROW: usize = IMAGES_ROW + IMAGE_CHOICES.len();

struct Preview {
    name: &'static str,
    area: Rect,
    dashboard: Result<Dashboard, String>,
}

struct Wizard {
    settings: Vec<Setting>,
    templates: Vec<&'static PanelTemplate>,
    new_setting_count: usize,
    new_template_count: usize,
    installed: Vec<String>,
    done: Vec<String>,
    picked: Vec<bool>,
    step: usize,
    cursor: usize,
    input: Option<String>,
    status: Option<Result<String, String>>,
    preview: Option<Preview>,
    pointer: Option<(u16, u16)>,
    pointing: bool,
    look: Look,
    images: Option<Images>,
    button_areas: Vec<(Rect, Action)>,
    advanced: bool,
    current: String,
    mode: Mode,
    theme_settings: Vec<Setting>,
    preset: usize,
    saved_preset: usize,
    previewed: (usize, Look),
    setup_labels: [String; 3],
    applying: Option<Receiver<Result<String, String>>>,
}

enum Mode {
    FirstRun,
    Upgrade { seen: String },
    Rerun,
}

mod draw;
mod wizard;

#[cfg(test)]
mod tests;
