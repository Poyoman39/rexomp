use std::io;
use std::iter;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
    MouseButton, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use semver::Version;

use crate::button::images::Images;
use crate::button::{self, ButtonStyle, Face, Look, State};
use crate::dashboard::Dashboard;
use crate::shell::{drain_events, now_ms, show_pointer};
use crate::templates::{PanelTemplate, TEMPLATES};
use crate::text::{Line, clean, fit, width};
use crate::theme::{BUTTON_KINDS, Theme, get_preset_index};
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
    wizard.images = wizard.look.images.then(Images::detect).flatten();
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

const THEME_KEYS: [&str; 2] = ["ui.color_theme", "ui.button_style"];

const STYLE_ROW: usize = COLOR_THEMES.len();

const CONTINUE_ROW: usize = STYLE_ROW + ButtonStyle::ALL.len();

fn build_setup_labels(year: i16) -> [String; 3] {
    let last = year - 1;
    [
        format!("Heeey, it's {year}, forms are so {last}: Configure with an Agent"),
        format!("It's {year}, forms are so {last}: Configure with an Agent"),
        "Configure with an Agent".to_owned(),
    ]
}

fn get_preset(settings: &[Setting]) -> usize {
    get_preset_index(
        settings
            .iter()
            .find(|setting| setting.path == THEME_KEYS[0])
            .and_then(|setting| setting.current.as_deref()),
    )
}

fn get_left_width(lines: &[(Option<usize>, Line)], area: Rect) -> u16 {
    u16::try_from(
        lines
            .iter()
            .map(|(_, line)| line.width())
            .max()
            .unwrap_or(0),
    )
    .unwrap_or(u16::MAX)
    .clamp(24, 40)
    .min(area.width)
}

fn split_bar(area: Rect) -> (Rect, Rect) {
    let height = button::HEIGHT.min(area.height);
    (
        Rect {
            height: area.height.saturating_sub(button::HEIGHT + 1),
            ..area
        },
        Rect {
            y: area.bottom() - height,
            height,
            ..area
        },
    )
}

fn to_radio(row: usize, cursor: usize, chosen: bool, name: &str) -> (Option<usize>, Line) {
    (
        Some(row),
        Line {
            spans: vec![
                to_marker(row == cursor),
                (
                    format!("{} {name}", if chosen { "●" } else { "○" }),
                    Style::default(),
                ),
            ],
        },
    )
}

fn to_heading(text: &str) -> (Option<usize>, Line) {
    (
        None,
        Line {
            spans: vec![(text.to_owned(), Theme::dim())],
        },
    )
}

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
    setup_labels: [String; 3],
    applying: Option<Receiver<Result<String, String>>>,
}

enum Mode {
    FirstRun,
    Upgrade { seen: String },
    Rerun,
}

const FONT: [(char, [&str; 3]); 18] = [
    ('A', ["▄▀▄", "█▀█", "▀ ▀"]),
    ('B', ["█▀▄", "█▀▄", "▀▀ "]),
    ('C', ["█▀▀", "█  ", "▀▀▀"]),
    ('D', ["█▀▄", "█ █", "▀▀ "]),
    ('E', ["█▀▀", "█▀ ", "▀▀▀"]),
    ('G', ["█▀▀", "█ █", "▀▀▀"]),
    ('H', ["█ █", "█▀█", "▀ ▀"]),
    ('I', ["▀█▀", " █ ", "▀▀▀"]),
    ('L', ["█  ", "█  ", "▀▀▀"]),
    ('M', ["█▄ ▄█", "█ ▀ █", "▀   ▀"]),
    ('N', ["█▄ █", "█ ▀█", "▀  ▀"]),
    ('O', ["█▀█", "█ █", "▀▀▀"]),
    ('R', ["█▀▄", "█▀▄", "▀ ▀"]),
    ('S', ["█▀▀", "▀▀█", "▀▀▀"]),
    ('T', ["▀█▀", " █ ", " ▀ "]),
    ('W', ["█   █", "█▄▀▄█", "▀   ▀"]),
    ('\'', ["█", " ", " "]),
    (' ', ["  ", "  ", "  "]),
];

fn build_big_rows(text: &str) -> Vec<String> {
    let glyphs: Vec<&[&str; 3]> = text
        .chars()
        .filter_map(|letter| {
            FONT.iter()
                .find(|(glyph, _)| *glyph == letter)
                .map(|(_, rows)| rows)
        })
        .collect();
    (0..3)
        .map(|row| {
            glyphs
                .iter()
                .map(|rows| rows[row])
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

fn get_mode(seen: Option<String>, current: &str) -> Mode {
    match seen {
        None => Mode::FirstRun,
        Some(seen)
            if Version::parse(&seen)
                .ok()
                .zip(Version::parse(current).ok())
                .is_some_and(|(seen, current)| seen < current) =>
        {
            Mode::Upgrade { seen }
        }
        Some(_) => Mode::Rerun,
    }
}

fn has_point(area: Rect, at: Option<(u16, u16)>) -> bool {
    at.is_some_and(|(x, y)| x >= area.x && x < area.right() && y >= area.y && y < area.bottom())
}

fn get_effective(setting: &Setting) -> Option<&str> {
    setting.current.as_deref().or(setting.detected.as_deref())
}

fn get_next_value(setting: &Setting) -> Option<String> {
    let effective = get_effective(setting);
    match &setting.choice {
        SettingChoice::Text => None,
        SettingChoice::Bool => Some((effective != Some("true")).to_string()),
        SettingChoice::Enum(values) => values
            .iter()
            .position(|value| Some(value.as_str()) == effective)
            .map_or(values.first(), |index| {
                values.get((index + 1) % values.len())
            })
            .cloned(),
    }
}

fn get_offset(cursor: usize, height: u16) -> usize {
    (cursor + 1).saturating_sub(usize::from(height))
}

fn to_columns(text: &str) -> u16 {
    u16::try_from(width(text)).unwrap_or(u16::MAX)
}

fn to_marker(selected: bool) -> (String, Style) {
    if selected {
        ("› ".to_owned(), Theme::key())
    } else {
        ("  ".to_owned(), Style::default())
    }
}

fn to_tag(index: usize, count: usize) -> Option<(String, Style)> {
    (count > 0).then(|| {
        if index < count {
            ("new ".to_owned(), Theme::get("accent"))
        } else {
            ("    ".to_owned(), Style::default())
        }
    })
}

const HELP_ROWS: u16 = 4;

impl Wizard {
    fn new(input: OnboardingInput) -> Wizard {
        let is_fresh = |since: &str| is_new(since, input.seen.as_deref(), &input.current);
        let (theme_settings, plain_settings): (Vec<Setting>, Vec<Setting>) = input
            .settings
            .into_iter()
            .partition(|setting| THEME_KEYS.contains(&setting.path.as_str()));
        let (new_settings, other_settings): (Vec<Setting>, Vec<Setting>) = plain_settings
            .into_iter()
            .partition(|setting| is_fresh(&setting.since));
        let preset = get_preset(&theme_settings);
        let (new_templates, other_templates): (Vec<_>, Vec<_>) = input
            .templates
            .into_iter()
            .partition(|template| is_fresh(template.since));
        let wizard = Wizard {
            picked: new_templates
                .iter()
                .chain(&other_templates)
                .map(|template| input.installed.iter().any(|name| name == template.name))
                .collect(),
            new_setting_count: new_settings.len(),
            new_template_count: new_templates.len(),
            settings: new_settings.into_iter().chain(other_settings).collect(),
            templates: new_templates.into_iter().chain(other_templates).collect(),
            installed: input.installed,
            done: input.done,
            step: 0,
            cursor: 0,
            input: None,
            status: None,
            preview: None,
            pointer: None,
            pointing: false,
            look: input.look,
            images: None,
            button_areas: Vec::new(),
            advanced: false,
            mode: get_mode(input.seen, &input.current),
            current: input.current,
            theme_settings,
            preset,
            saved_preset: preset,
            setup_labels: build_setup_labels(jiff::ZonedDateTime::now().date().year()),
            applying: None,
        };
        let step = input
            .step
            .and_then(|name| STEPS.iter().position(|step| step.name == name))
            .unwrap_or_else(|| wizard.get_next_step(0));
        let started = Wizard { step, ..wizard };
        Wizard {
            cursor: started.get_start_cursor(),
            ..started
        }
    }

    fn get_start_cursor(&self) -> usize {
        STEPS.get(self.step).map_or(0, |step| (step.start)(self))
    }

    fn get_next_step(&self, from: usize) -> usize {
        STEPS
            .iter()
            .enumerate()
            .skip(from)
            .find(|(_, step)| !self.has_done(step.name) && (step.rows)(self) > 0)
            .map_or(STEPS.len(), |(index, _)| index)
    }

    fn has_done(&self, name: &str) -> bool {
        self.done.iter().any(|step| step == name)
    }

    fn is_over(&self) -> bool {
        self.step >= STEPS.len()
    }

    fn press(&mut self, key: KeyCode, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        if self.input.is_some() {
            self.press_input(key, host);
            return None;
        }
        let step = STEPS.get(self.step)?;
        match key {
            KeyCode::Char('s') => {
                host.finish();
                Some(Outcome::Skipped)
            }
            KeyCode::Char('q') | KeyCode::Esc => Some(Outcome::Later),
            KeyCode::Up => {
                self.cursor = self.cursor.saturating_sub(1);
                None
            }
            KeyCode::Down => {
                self.cursor = (self.cursor + 1).min((step.rows)(self).saturating_sub(1));
                None
            }
            KeyCode::Right | KeyCode::Tab => {
                self.has_next().then(|| (step.next)(self, host)).flatten()
            }
            KeyCode::Left | KeyCode::BackTab => {
                self.show_previous();
                None
            }
            key => (step.press)(self, key, host),
        }
    }

    fn show_previous(&mut self) {
        if let Some(previous) = STEPS
            .iter()
            .take(self.step)
            .rposition(|step| (step.rows)(self) > 0)
        {
            self.show_step(previous);
        }
    }

    fn has_next(&self) -> bool {
        STEPS
            .iter()
            .skip(self.step + 1)
            .any(|step| (step.rows)(self) > 0)
    }

    fn show_step(&mut self, index: usize) {
        self.step = index;
        self.cursor = self.get_start_cursor();
        self.preview = None;
    }

    fn press_input(&mut self, key: KeyCode, host: &mut dyn OnboardingHost) {
        match key {
            KeyCode::Enter => {
                if let Some(raw) = self.input.take() {
                    self.set_value(raw, host);
                }
            }
            KeyCode::Esc => self.input = None,
            KeyCode::Backspace => {
                if let Some(text) = self.input.as_mut() {
                    text.pop();
                }
            }
            KeyCode::Char(c) => {
                if let Some(text) = self.input.as_mut() {
                    text.push(c);
                }
            }
            _ => {}
        }
    }

    fn press_settings(&mut self, key: KeyCode, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        match key {
            KeyCode::Char('a') => {
                self.advanced = !self.advanced;
                self.cursor = 0;
                None
            }
            KeyCode::Char('c') => self.run_action(Action::OpenConfig, host),
            KeyCode::Char('d') => self.run_action(Action::OpenDefaults, host),
            KeyCode::Char('i') => self.run_action(Action::OpenSetup, host),
            KeyCode::Enter | KeyCode::Char(' ') => self.change_setting(host),
            _ => None,
        }
    }

    fn change_setting(&mut self, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        let Some(setting) = self
            .get_setting_index()
            .and_then(|index| self.settings.get(index))
        else {
            return self.advance(host);
        };
        match get_next_value(setting) {
            Some(raw) => self.set_value(raw, host),
            None => self.input = Some(get_effective(setting).unwrap_or_default().to_owned()),
        }
        None
    }

    fn get_shown_settings(&self) -> Vec<(usize, &Setting)> {
        self.settings
            .iter()
            .enumerate()
            .filter(|(_, setting)| self.advanced || setting.simple)
            .collect()
    }

    fn get_setting_index(&self) -> Option<usize> {
        self.get_shown_settings()
            .get(self.cursor)
            .map(|(index, _)| *index)
    }

    fn run_action(&mut self, action: Action, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        match action {
            Action::Continue => STEPS
                .get(self.step)
                .and_then(|step| (step.next)(self, host)),
            Action::OpenConfig => {
                self.status = Some(host.open_config());
                None
            }
            Action::OpenDefaults => {
                self.status = Some(host.open_defaults());
                None
            }
            Action::OpenSetup => {
                self.status = Some(host.open_setup());
                None
            }
            Action::Show(index) => {
                self.show_step(index);
                None
            }
            Action::Row(row) => {
                self.cursor = row;
                STEPS
                    .get(self.step)
                    .and_then(|step| (step.press)(self, KeyCode::Char(' '), host))
            }
        }
    }

    fn set_value(&mut self, raw: String, host: &mut dyn OnboardingHost) {
        let Some(setting) = self
            .get_setting_index()
            .and_then(|index| self.settings.get_mut(index))
        else {
            return;
        };
        let result = host.set(&setting.path, &raw);
        if result.is_ok() {
            setting.current = Some(raw);
        }
        self.status = Some(result);
    }

    fn press_templates(&mut self, key: KeyCode, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        match key {
            KeyCode::Char(' ') => {
                if let Some(picked) = self.picked.get_mut(self.cursor) {
                    *picked = !*picked;
                }
                None
            }
            KeyCode::Enter => self.apply_templates(host),
            _ => None,
        }
    }

    fn apply_templates(&mut self, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        let names: Vec<&str> = self
            .templates
            .iter()
            .zip(&self.picked)
            .filter(|(_, picked)| **picked)
            .map(|(template, _)| template.name)
            .collect();
        if names.is_empty() {
            return self.advance(host);
        }
        if self.applying.is_none() {
            self.applying = Some(host.apply_templates(&names));
            self.status = None;
        }
        self.leave(host)
    }

    fn receive_apply(&mut self, host: &mut dyn OnboardingHost, closing: Option<Outcome>) {
        let received = self
            .applying
            .as_ref()
            .and_then(|receiver| match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(
                    "the templates apply stopped without a result".to_owned(),
                )),
            });
        if let Some(result) = received {
            self.applying = None;
            if result.is_ok() && !matches!(closing, Some(Outcome::Finished | Outcome::Skipped)) {
                self.mark_done("templates", host);
            }
            self.status = Some(result);
        }
    }

    fn press_theme(&mut self, key: KeyCode, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        match key {
            KeyCode::Char(' ') | KeyCode::Enter if self.cursor < STYLE_ROW => {
                self.preset = self.cursor;
                Theme::set_preset(self.preset);
                self.clear_images();
                None
            }
            KeyCode::Char(' ') | KeyCode::Enter if self.cursor < CONTINUE_ROW => {
                self.look = Look {
                    style: ButtonStyle::ALL[self.cursor - STYLE_ROW],
                    ..self.look
                };
                self.clear_images();
                None
            }
            KeyCode::Enter => self.save_theme(host),
            _ => None,
        }
    }

    fn clear_images(&mut self) {
        if let Some(images) = self.images.as_mut() {
            images.clear();
        }
    }

    fn get_look(&self) -> Look {
        Look {
            images: self.look.images && self.images.is_some(),
            ..self.look
        }
    }

    fn save_theme(&mut self, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        let values = [COLOR_THEMES[self.preset], self.look.style.name()];
        let results: Vec<Result<String, String>> = THEME_KEYS
            .iter()
            .zip(values)
            .map(|(path, raw)| host.set(path, raw))
            .collect();
        let saved = results.iter().all(Result::is_ok);
        self.status = results.into_iter().find(Result::is_err).or_else(|| {
            Some(Ok(format!(
                "color theme {} · button style {}",
                values[0], values[1]
            )))
        });
        if saved {
            self.saved_preset = self.preset;
            self.advance(host)
        } else {
            None
        }
    }

    fn get_theme_template(&self) -> Option<&'static PanelTemplate> {
        self.templates
            .iter()
            .zip(&self.picked)
            .find(|(_, picked)| **picked)
            .map(|(template, _)| *template)
            .or_else(|| self.templates.first().copied())
    }

    fn advance(&mut self, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        let name = STEPS.get(self.step)?.name;
        self.mark_done(name, host);
        self.leave(host)
    }

    fn mark_done(&mut self, name: &str, host: &mut dyn OnboardingHost) {
        host.mark_done(name);
        if !self.has_done(name) {
            self.done.push(name.to_owned());
        }
    }

    fn leave(&mut self, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        self.step = self.get_next_step(self.step + 1);
        self.cursor = self.get_start_cursor();
        self.preview = None;
        self.is_over().then(|| {
            host.finish();
            Outcome::Finished
        })
    }

    fn run(
        &mut self,
        terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
        host: &mut dyn OnboardingHost,
    ) -> io::Result<Outcome> {
        let mut closing = None;
        loop {
            self.receive_apply(host, closing);
            if let Some(outcome) = closing.filter(|_| self.applying.is_none()) {
                return Ok(outcome);
            }
            terminal.try_draw(|frame| {
                self.render(frame.area(), frame.buffer_mut(), now_ms());
                self.images.as_mut().map_or(Ok(()), Images::flush)
            })?;
            if let Some(over) = self.track_pointer() {
                let _ = show_pointer(over);
            }
            if self.applying.is_some() && !event::poll(Duration::from_millis(SPINNER_TICK_MS))? {
                continue;
            }
            let received = event::read()?;
            if closing.is_none() {
                closing = self.handle(received, host);
            }
        }
    }

    fn handle(&mut self, received: Event, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        match received {
            Event::Key(key)
                if key.kind == KeyEventKind::Press
                    && key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.code == KeyCode::Char('c') =>
            {
                Some(Outcome::Later)
            }
            Event::Key(key) if key.kind == KeyEventKind::Press => self.press(key.code, host),
            Event::Mouse(mouse) if mouse.kind == MouseEventKind::Moved => {
                self.move_pointer(mouse.column, mouse.row);
                None
            }
            Event::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => {
                self.click(mouse.column, mouse.row, host)
            }
            _ => None,
        }
    }

    fn move_pointer(&mut self, x: u16, y: u16) {
        self.pointer = Some((x, y));
    }

    fn click(&mut self, x: u16, y: u16, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        self.move_pointer(x, y);
        self.input
            .is_none()
            .then(|| {
                self.button_areas
                    .iter()
                    .find(|(area, _)| has_point(*area, self.pointer))
                    .map(|(_, action)| *action)
            })
            .flatten()
            .and_then(|action| self.run_action(action, host))
    }

    fn track_pointer(&mut self) -> Option<bool> {
        let over = self
            .preview
            .as_ref()
            .and_then(|preview| preview.dashboard.as_ref().ok())
            .is_some_and(Dashboard::has_pointer_target)
            || self
                .button_areas
                .iter()
                .any(|(area, _)| has_point(*area, self.pointer));
        (over != self.pointing).then(|| {
            self.pointing = over;
            over
        })
    }

    fn get_track_style(&self, index: usize, step: &Step) -> Style {
        if index == self.step {
            Theme::key()
        } else if self.has_done(step.name) {
            Theme::get("ok")
        } else if (step.rows)(self) == 0 {
            Theme::dim()
        } else {
            Style::default()
        }
    }

    fn get_title_texts(&self) -> [String; 2] {
        let current = &self.current;
        match &self.mode {
            Mode::FirstRun => [
                "WELCOME".to_owned(),
                format!("rexomp {current} · first-time setup"),
            ],
            Mode::Upgrade { seen } => [
                "WHAT'S NEW".to_owned(),
                format!("rexomp {seen} → {current}"),
            ],
            Mode::Rerun => [
                "ONBOARDING".to_owned(),
                format!("rexomp {current} · review your settings and templates"),
            ],
        }
    }

    fn draw_title(&self, area: Rect, buf: &mut Buffer) -> u16 {
        let [word, caption] = self.get_title_texts();
        let big = build_big_rows(&word);
        let fits = big
            .first()
            .is_some_and(|row| row.chars().count() < usize::from(area.width));
        let lines: Vec<String> = big
            .into_iter()
            .filter(|_| fits)
            .chain(iter::once(caption))
            .collect();
        let style = Theme::title().add_modifier(Modifier::BOLD);
        lines
            .iter()
            .zip(area.y..area.y + area.height)
            .for_each(|(text, y)| {
                Line {
                    spans: vec![(format!(" {text}"), style)],
                }
                .draw(buf, area.x, y, area.width, Style::default())
            });
        u16::try_from(lines.len()).unwrap_or(area.height)
    }

    fn render(&mut self, screen: Rect, buf: &mut Buffer, now: u64) {
        let Some(step) = STEPS
            .get(self.step)
            .or_else(|| self.applying.as_ref().and(STEPS.last()))
        else {
            return;
        };
        let offset = self.draw_title(screen, buf) + 1;
        let area = Rect {
            y: screen.y + offset,
            height: screen.height.saturating_sub(offset),
            ..screen
        };
        let bottom = area.y + area.height;
        let track = Line {
            spans: iter::once((TRACK_TITLE.to_owned(), Theme::title()))
                .chain(STEPS.iter().enumerate().flat_map(|(index, each)| {
                    [
                        (TRACK_SEPARATOR.to_owned(), Theme::dim()),
                        (each.name.to_owned(), self.get_track_style(index, each)),
                    ]
                }))
                .collect(),
        };
        let crumbs = self.get_track_areas(area, track.width() <= usize::from(area.width));
        let heading = Line {
            spans: vec![(format!(" {}", step.title), Theme::title())],
        };
        let status = Line {
            spans: self
                .status
                .iter()
                .map(|result| match result {
                    Ok(text) => (format!(" {}", clean(text)), Theme::get("ok")),
                    Err(text) => (format!(" {}", clean(text)), Theme::get("error")),
                })
                .collect(),
        };
        let footer = self.get_footer(step, now);
        [(track, area.y), (heading, area.y + 2)]
            .into_iter()
            .chain([
                (status, bottom.saturating_sub(2)),
                (footer, bottom.saturating_sub(1)),
            ])
            .filter(|(_, y)| (area.y..bottom).contains(y))
            .for_each(|(line, y)| line.draw(buf, area.x, y, area.width, Style::default()));
        let body = Rect::new(
            area.x + 1,
            area.y + 4,
            area.width.saturating_sub(2),
            area.height.saturating_sub(7),
        );
        self.button_areas = crumbs;
        (step.draw)(self, body, buf, now);
        self.draw_continue(body, step, buf);
    }

    fn get_track_areas(&self, area: Rect, fits: bool) -> Vec<(Rect, Action)> {
        STEPS
            .iter()
            .enumerate()
            .scan(
                area.x.saturating_add(to_columns(TRACK_TITLE)),
                |x, (index, each)| {
                    let start = x.saturating_add(to_columns(TRACK_SEPARATOR));
                    *x = start.saturating_add(to_columns(each.name));
                    Some((index, each, Rect::new(start, area.y, *x - start, 1)))
                },
            )
            .filter(|(index, each, rect)| {
                *index != self.step
                    && (each.rows)(self) > 0
                    && area.height > 0
                    && (fits || rect.right() < area.right())
            })
            .map(|(index, _, rect)| (rect, Action::Show(index)))
            .collect()
    }

    fn get_footer(&self, step: &Step, now: u64) -> Line {
        let frame = usize::try_from(now / SPINNER_TICK_MS).unwrap_or(0) % SPINNER.len();
        Line {
            spans: if self.applying.is_some() {
                vec![
                    (format!(" {} ", SPINNER[frame]), Theme::key()),
                    (APPLYING.to_owned(), Theme::dim()),
                ]
            } else {
                vec![(
                    format!(
                        " {}",
                        self.input
                            .as_ref()
                            .map_or((step.footer)(self), |_| INPUT_FOOTER)
                    ),
                    Theme::dim(),
                )]
            },
        }
    }

    fn get_continue_label(&self) -> &'static str {
        if self.has_next() { CONTINUE } else { FINISH }
    }

    fn draw_continue(&mut self, body: Rect, step: &Step, buf: &mut Buffer) {
        let (_, bar) = split_bar(body);
        let label = self.get_continue_label();
        let face = Face {
            key: "Enter",
            label,
            kind: Theme::button_kind(if label == FINISH { "finish" } else { "start" })
                .unwrap_or(BUTTON_KINDS[0].1),
        };
        let selected = (step.continue_row)(self) == Some(self.cursor);
        let x = bar.right().saturating_sub(button::width(label));
        self.draw_button(bar, (x, bar.y), face, selected, Action::Continue, buf);
    }

    fn draw_button(
        &mut self,
        area: Rect,
        (x, y): (u16, u16),
        face: Face<'_>,
        selected: bool,
        action: Action,
        buf: &mut Buffer,
    ) -> u16 {
        let rect = Rect::new(x, y, button::width(face.label), button::HEIGHT);
        if area.intersection(rect) != rect {
            return x;
        }
        let state = State {
            hover: has_point(rect, self.pointer),
            selected,
            ..State::default()
        };
        button::paint(
            buf,
            rect,
            &face,
            self.get_look(),
            state,
            self.images.as_mut(),
        );
        self.button_areas.push((rect, action));
        rect.right() + 1
    }

    fn draw_list(
        &mut self,
        lines: Vec<(Option<usize>, Line)>,
        area: Rect,
        buf: &mut Buffer,
    ) -> u16 {
        let at = lines
            .iter()
            .position(|(row, _)| *row == Some(self.cursor))
            .unwrap_or(lines.len().saturating_sub(1));
        let shown = lines.len().min(usize::from(area.height));
        lines
            .into_iter()
            .skip(get_offset(at, area.height))
            .take(usize::from(area.height))
            .zip(area.y..)
            .for_each(|((row, line), y)| {
                line.draw(buf, area.x, y, area.width, Style::default());
                if let Some(row) = row {
                    self.button_areas
                        .push((Rect::new(area.x, y, area.width, 1), Action::Row(row)));
                }
            });
        u16::try_from(shown).unwrap_or(area.height)
    }

    fn get_setting_line(&self, row: usize, index: usize, setting: &Setting, column: usize) -> Line {
        let selected = row == self.cursor;
        let value = match (
            self.input.as_ref().filter(|_| selected),
            &setting.current,
            &setting.detected,
        ) {
            (Some(text), _, _) => (format!("{text}▏"), Theme::key()),
            (None, Some(current), _) => (clean(current), Style::default()),
            (None, None, Some(detected)) => {
                (format!("{} (detected)", clean(detected)), Theme::dim())
            }
            (None, None, None) => ("unset".to_owned(), Theme::dim()),
        };
        let path_style = if selected {
            Theme::title()
        } else {
            Style::default()
        };
        Line {
            spans: iter::once(to_marker(selected))
                .chain(to_tag(index, self.new_setting_count))
                .chain([
                    (
                        format!("{}  ", fit(&setting.path, column, false)),
                        path_style,
                    ),
                    value,
                ])
                .collect(),
        }
    }

    fn draw_settings(&mut self, body: Rect, buf: &mut Buffer, _now: u64) {
        let (area, bar) = split_bar(body);
        let shown = self.get_shown_settings();
        let column = shown
            .iter()
            .map(|(_, setting)| width(&setting.path))
            .max()
            .unwrap_or(0)
            .min(usize::from(area.width) / 2);
        let lines: Vec<(Option<usize>, Line)> = shown
            .iter()
            .enumerate()
            .map(|(row, (index, setting))| {
                (
                    Some(row),
                    self.get_setting_line(row, *index, setting, column),
                )
            })
            .collect();
        let selected = shown.get(self.cursor).map(|(index, _)| *index);
        let list = Rect {
            height: area.height.saturating_sub(HELP_ROWS),
            ..area
        };
        let rows = self.draw_list(lines, list, buf);
        let buttons = Rect {
            width: bar
                .width
                .saturating_sub(button::width(self.get_continue_label()) + 1),
            ..bar
        };
        let after = SETTINGS_BUTTONS
            .iter()
            .fold(buttons.x, |x, (key, label, action)| {
                let face = Face {
                    key,
                    label,
                    kind: Theme::button_kind("editor").unwrap_or(BUTTON_KINDS[0].1),
                };
                self.draw_button(buttons, (x, buttons.y), face, false, *action, buf)
            });
        let label = self
            .setup_labels
            .iter()
            .find(|label| button::width(label) <= buttons.right().saturating_sub(after))
            .or(self.setup_labels.last())
            .cloned()
            .unwrap_or_default();
        let face = Face {
            key: "i",
            label: &label,
            kind: Theme::button_kind("start").unwrap_or(BUTTON_KINDS[0].1),
        };
        self.draw_button(
            buttons,
            (after, buttons.y),
            face,
            false,
            Action::OpenSetup,
            buf,
        );
        let Some(setting) = selected.and_then(|index| self.settings.get(index)) else {
            return;
        };
        let values = match &setting.choice {
            SettingChoice::Enum(values) => Some(format!("values: {}", values.join(" · "))),
            SettingChoice::Text | SettingChoice::Bool => None,
        };
        iter::once(setting.description.as_str())
            .chain(values.as_deref())
            .zip(list.y + rows + 1..list.y + rows + HELP_ROWS)
            .for_each(|(text, y)| {
                Line {
                    spans: vec![(format!("  {text}"), Theme::dim())],
                }
                .draw(buf, area.x, y, area.width, Style::default());
            });
    }

    fn draw_templates(&mut self, body: Rect, buf: &mut Buffer, now: u64) {
        let (area, _) = split_bar(body);
        let lines: Vec<(Option<usize>, Line)> = self
            .templates
            .iter()
            .zip(&self.picked)
            .enumerate()
            .map(|(index, (template, picked))| {
                (
                    Some(index),
                    Line {
                        spans: iter::once(to_marker(index == self.cursor))
                            .chain(to_tag(index, self.new_template_count))
                            .chain(iter::once((
                                format!("[{}] {}", if *picked { "x" } else { " " }, template.name),
                                Style::default(),
                            )))
                            .chain(
                                self.installed
                                    .iter()
                                    .any(|name| name == template.name)
                                    .then(|| ("  installed".to_owned(), Theme::dim())),
                            )
                            .collect(),
                    },
                )
            })
            .collect();
        let left = get_left_width(&lines, area);
        self.draw_list(
            lines,
            Rect {
                width: left,
                ..area
            },
            buf,
        );
        let template = self.templates.get(self.cursor).copied();
        let caption = template.map_or("", |template| template.description);
        self.draw_side(area, left, template, caption, buf, now);
    }

    fn draw_theme(&mut self, body: Rect, buf: &mut Buffer, now: u64) {
        let (area, _) = split_bar(body);
        let lines: Vec<(Option<usize>, Line)> = iter::once(to_heading("Colors"))
            .chain(
                COLOR_THEMES
                    .iter()
                    .enumerate()
                    .map(|(row, name)| to_radio(row, self.cursor, row == self.preset, name)),
            )
            .chain(iter::once((None, Line::default())))
            .chain(iter::once(to_heading("Buttons")))
            .chain(ButtonStyle::ALL.iter().enumerate().map(|(index, style)| {
                to_radio(
                    STYLE_ROW + index,
                    self.cursor,
                    *style == self.look.style,
                    style.name(),
                )
            }))
            .collect();
        let left = get_left_width(&lines, area);
        self.draw_list(
            lines,
            Rect {
                width: left,
                ..area
            },
            buf,
        );
        let template = self.get_theme_template();
        self.draw_side(area, left, template, "Preview on sample data", buf, now);
    }

    fn draw_side(
        &mut self,
        area: Rect,
        left: u16,
        template: Option<&'static PanelTemplate>,
        caption: &str,
        buf: &mut Buffer,
        now: u64,
    ) {
        let right = Rect::new(
            area.x + left + 2,
            area.y,
            area.width.saturating_sub(left + 2),
            area.height,
        );
        if right.width == 0 || right.height < 3 {
            return;
        }
        Line {
            spans: vec![(caption.to_owned(), Theme::dim())],
        }
        .draw(buf, right.x, right.y, right.width, Style::default());
        self.draw_preview(
            template,
            Rect {
                y: right.y + 2,
                height: right.height - 2,
                ..right
            },
            buf,
            now,
        );
    }

    fn draw_preview(
        &mut self,
        template: Option<&'static PanelTemplate>,
        area: Rect,
        buf: &mut Buffer,
        now: u64,
    ) {
        let fresh = self.preview.as_ref().is_some_and(|preview| {
            template.is_some_and(|template| template.name == preview.name) && preview.area == area
        });
        if !fresh {
            self.preview = template.map(|template| Preview {
                name: template.name,
                area,
                dashboard: template
                    .build_preview(area.width, area.height, now)
                    .map_err(|errors| {
                        errors
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join("; ")
                    }),
            });
        }
        let pointer = self.pointer;
        let look = self.look;
        match self.preview.as_mut().map(|preview| &mut preview.dashboard) {
            Some(Ok(dashboard)) => {
                dashboard.hover = pointer;
                dashboard.look = look;
                dashboard.images = self.images.take();
                dashboard.render(area, buf, now);
                self.images = dashboard.images.take();
            }
            Some(Err(message)) => Line {
                spans: vec![(format!("preview failed: {message}"), Theme::get("error"))],
            }
            .draw(buf, area.x, area.y, area.width, Style::default()),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests;
