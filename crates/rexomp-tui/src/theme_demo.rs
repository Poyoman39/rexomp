use std::collections::HashMap;
use std::io;

use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

use crate::dashboard::Dashboard;
use crate::data::SourceData;
use crate::def::{DEFAULT, DefError, Definition, Definitions, LayerText};
use crate::shell::now_ms;
use crate::theme::{PRESETS, Theme};

const SAMPLES: &str = include_str!("theme_demo.json");

type DemoTerminal = Terminal<CrosstermBackend<io::Stdout>>;

pub fn run_theme_demo() -> io::Result<()> {
    Theme::set_preset(0);
    let mut dash = Dashboard::new(build_definition()?, "master", "theme demo");
    let samples: HashMap<String, SourceData> =
        serde_json::from_str(SAMPLES).map_err(io::Error::other)?;
    let fetched_at = now_ms().saturating_sub(120_000);
    samples.into_iter().for_each(|(id, sample)| {
        dash.set_data(
            &id,
            SourceData {
                fetched_at: Some(fetched_at),
                ..sample
            },
        )
    });
    enable_raw_mode()?;
    execute!(io::stdout(), EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    terminal.hide_cursor()?;
    let result = run_loop(&mut terminal, &mut dash);
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = terminal.show_cursor();
    let _ = disable_raw_mode();
    result
}

fn run_loop(terminal: &mut DemoTerminal, dash: &mut Dashboard) -> io::Result<()> {
    draw(terminal, dash)?;
    dash.key("Tab");
    std::iter::repeat_with(|| step(terminal, dash))
        .find(|outcome| !matches!(outcome, Ok(true)))
        .unwrap_or(Ok(false))
        .map(|_| ())
}

fn draw(terminal: &mut DemoTerminal, dash: &mut Dashboard) -> io::Result<()> {
    terminal
        .draw(|frame| dash.render(frame.area(), frame.buffer_mut(), now_ms()))
        .map(|_| ())
}

fn step(terminal: &mut DemoTerminal, dash: &mut Dashboard) -> io::Result<bool> {
    draw(terminal, dash)?;
    let Event::Key(key) = event::read()? else {
        return Ok(true);
    };
    if key.kind != KeyEventKind::Press {
        return Ok(true);
    }
    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => Ok(false),
        KeyCode::Char(digit) if digit.is_ascii_digit() => {
            Theme::set_preset((digit.to_digit(10).unwrap_or(1) as usize + 9) % 10);
            dash.set_definition(build_definition()?);
            Ok(true)
        }
        KeyCode::Char('r') => {
            Theme::set_rainbow(!Theme::has_rainbow());
            dash.set_definition(build_definition()?);
            Ok(true)
        }
        KeyCode::Up => {
            dash.key("Up");
            Ok(true)
        }
        KeyCode::Down => {
            dash.key("Down");
            Ok(true)
        }
        _ => Ok(true),
    }
}

fn build_definition() -> io::Result<Definition> {
    let preset = Theme::preset();
    let index = PRESETS
        .iter()
        .position(|candidate| candidate.name == preset.name)
        .unwrap_or(0);
    let mode = if Theme::has_rainbow() {
        "rainbow"
    } else {
        "single"
    };
    let layer = format!(
        "[styles]\nselected = \"{selected}\"\nselected_inactive = \"{inactive}\"\n\n[views.master.header]\nleft = \" theme {number} {name} · {mode}\"\nright = \"1-9 0 theme · r rainbow · ↑↓ row · q quit \"\n",
        selected = preset.selected,
        inactive = preset.selected_inactive,
        number = (index + 1) % 10,
        name = preset.name,
    );
    Definitions::load(&[
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        },
        LayerText {
            file: None,
            text: layer,
        },
    ])
    .map_err(to_io_error)
}

fn to_io_error(errors: Vec<DefError>) -> io::Error {
    io::Error::other(errors.first().map(ToString::to_string).unwrap_or_default())
}
