use std::io;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{
    self, Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use semver::Version;

use super::{
    Action, CONTINUE_ROW, IMAGE_CHOICES, IMAGES_ROW, Mode, OnboardingHost, OnboardingInput,
    Outcome, SPINNER_TICK_MS, STEPS, STYLE_ROW, Setting, SettingChoice, THEME_KEYS, Wizard, is_new,
};
use crate::button::images::Images;
use crate::button::{ButtonStyle, Look};
use crate::dashboard::{Dashboard, covers};
use crate::shell::{now_ms, show_pointer};
use crate::templates::PanelTemplate;
use crate::theme::{Theme, get_preset_index};
use rexomp_config::COLOR_THEMES;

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

fn get_images(settings: &[Setting], fallback: bool) -> bool {
    settings
        .iter()
        .find(|setting| setting.path == THEME_KEYS[2])
        .and_then(get_effective)
        .and_then(|raw| raw.parse().ok())
        .unwrap_or(fallback)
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

impl Wizard {
    pub(super) fn new(input: OnboardingInput) -> Wizard {
        let is_fresh = |since: &str| is_new(since, input.seen.as_deref(), &input.current);
        let (theme_settings, plain_settings): (Vec<Setting>, Vec<Setting>) = input
            .settings
            .into_iter()
            .partition(|setting| THEME_KEYS.contains(&setting.path.as_str()));
        let (new_settings, other_settings): (Vec<Setting>, Vec<Setting>) = plain_settings
            .into_iter()
            .partition(|setting| is_fresh(&setting.since));
        let preset = get_preset(&theme_settings);
        let look = Look {
            images: get_images(&theme_settings, input.look.images),
            ..input.look
        };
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
            look,
            images: None,
            button_areas: Vec::new(),
            advanced: false,
            mode: get_mode(input.seen, &input.current),
            current: input.current,
            theme_settings,
            preset,
            saved_preset: preset,
            previewed: (preset, look),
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

    pub(super) fn has_done(&self, name: &str) -> bool {
        self.done.iter().any(|step| step == name)
    }

    pub(super) fn is_over(&self) -> bool {
        self.step >= STEPS.len()
    }

    pub(super) fn press(&mut self, key: KeyCode, host: &mut dyn OnboardingHost) -> Option<Outcome> {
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

    pub(super) fn has_next(&self) -> bool {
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

    pub(super) fn press_settings(
        &mut self,
        key: KeyCode,
        host: &mut dyn OnboardingHost,
    ) -> Option<Outcome> {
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

    pub(super) fn get_shown_settings(&self) -> Vec<(usize, &Setting)> {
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

    pub(super) fn press_templates(
        &mut self,
        key: KeyCode,
        host: &mut dyn OnboardingHost,
    ) -> Option<Outcome> {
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

    pub(super) fn apply_templates(&mut self, host: &mut dyn OnboardingHost) -> Option<Outcome> {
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

    pub(super) fn receive_apply(
        &mut self,
        host: &mut dyn OnboardingHost,
        closing: Option<Outcome>,
    ) {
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

    pub(super) fn press_theme(
        &mut self,
        key: KeyCode,
        host: &mut dyn OnboardingHost,
    ) -> Option<Outcome> {
        match key {
            KeyCode::Char(' ') | KeyCode::Enter if self.cursor < CONTINUE_ROW => {
                (self.preset, self.look) = self.get_previewed_theme();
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

    pub(super) fn get_previewed_theme(&self) -> (usize, Look) {
        let row = STEPS
            .get(self.step)
            .filter(|step| step.name == "theme")
            .map(|_| self.cursor);
        let preset = row.filter(|row| *row < STYLE_ROW).unwrap_or(self.preset);
        let style = row
            .and_then(|row| row.checked_sub(STYLE_ROW))
            .and_then(|index| ButtonStyle::ALL.get(index))
            .copied()
            .unwrap_or(self.look.style);
        let images = row
            .and_then(|row| row.checked_sub(IMAGES_ROW))
            .and_then(|index| IMAGE_CHOICES.get(index))
            .map_or(self.look.images, |(images, _)| *images);
        (
            preset,
            Look {
                style,
                images,
                ..self.look
            },
        )
    }

    pub(super) fn apply_previewed_theme(&mut self) {
        let previewed = self.get_previewed_theme();
        if previewed != self.previewed {
            Theme::set_preset(previewed.0);
            self.clear_images();
            self.previewed = previewed;
        }
    }

    pub(super) fn get_look(&self) -> Look {
        let (_, look) = self.previewed;
        Look {
            images: look.images && self.images.is_some(),
            ..look
        }
    }

    pub(super) fn save_theme(&mut self, host: &mut dyn OnboardingHost) -> Option<Outcome> {
        let form = IMAGE_CHOICES
            .iter()
            .find(|(images, _)| *images == self.look.images)
            .map_or("", |(_, name)| *name);
        let values = [
            COLOR_THEMES[self.preset],
            self.look.style.name(),
            if self.look.images { "true" } else { "false" },
        ];
        let results: Vec<Result<String, String>> = THEME_KEYS
            .iter()
            .zip(values)
            .map(|(path, raw)| host.set(path, raw))
            .collect();
        let saved = results.iter().all(Result::is_ok);
        self.status = results.into_iter().find(Result::is_err).or_else(|| {
            Some(Ok(format!(
                "color theme {} · button style {} · buttons as {form}",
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

    pub(super) fn get_theme_template(&self) -> Option<&'static PanelTemplate> {
        self.templates
            .iter()
            .zip(&self.picked)
            .find(|(_, picked)| **picked)
            .map(|(template, _)| *template)
            .or_else(|| self.templates.first().copied())
    }

    pub(super) fn advance(&mut self, host: &mut dyn OnboardingHost) -> Option<Outcome> {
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

    pub(super) fn run(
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

    pub(super) fn move_pointer(&mut self, x: u16, y: u16) {
        self.pointer = Some((x, y));
    }

    pub(super) fn click(
        &mut self,
        x: u16,
        y: u16,
        host: &mut dyn OnboardingHost,
    ) -> Option<Outcome> {
        self.move_pointer(x, y);
        self.input
            .is_none()
            .then(|| {
                self.button_areas
                    .iter()
                    .find(|(area, _)| covers(*area, self.pointer))
                    .map(|(_, action)| *action)
            })
            .flatten()
            .and_then(|action| self.run_action(action, host))
    }

    pub(super) fn track_pointer(&mut self) -> Option<bool> {
        let over = self
            .preview
            .as_ref()
            .and_then(|preview| preview.dashboard.as_ref().ok())
            .is_some_and(Dashboard::has_pointer_target)
            || self
                .button_areas
                .iter()
                .any(|(area, _)| covers(*area, self.pointer));
        (over != self.pointing).then(|| {
            self.pointing = over;
            over
        })
    }
}
