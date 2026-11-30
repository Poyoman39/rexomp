mod actions;
mod app;
mod view;

use crate::button::Theme;
use crate::config::{self, Notion};
use crate::screensaver::Idle;
use crate::{Result, assistant, whats_new};
use app::App;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event};
use ratatui::crossterm::execute;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_secs(5);

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App, idle: &mut Idle) -> Result<()> {
    while !app.quit {
        app.refresh();
        app.assist();
        let deadline = Instant::now() + REFRESH;
        while !app.quit && Instant::now() < deadline {
            if idle.running() {
                if idle.frame_due() {
                    terminal.draw(|frame| idle.animate(frame.buffer_mut()))?;
                }
            } else if idle.due() {
                let screen = terminal
                    .draw(|frame| view::draw(frame, app))?
                    .buffer
                    .clone();
                idle.start(screen);
            } else {
                app.update_extras();
                terminal.draw(|frame| view::draw(frame, app))?;
                app.pointer();
            }
            if event::poll(idle.wait(deadline))? {
                match event::read()? {
                    Event::Key(_) | Event::Mouse(_) if idle.input() => {}
                    Event::Key(key) => app.key(key),
                    Event::Mouse(mouse) => app.mouse(mouse),
                    Event::Resize(..) => idle.stop(),
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

pub fn run(
    notion: Option<Notion>,
    zed_tasks: Option<PathBuf>,
    editor: String,
    (theme, warning): (Theme, Option<String>),
    assistant: Option<config::Assistant>,
    idle_minutes: u64,
) -> Result<()> {
    let watching = assistant
        .as_ref()
        .map(|assistant| assistant::new(assistant, notion.as_ref()))
        .transpose();
    let mut app = App::new(notion, zed_tasks, editor, theme);
    app.status = warning.map(|warning| (warning, true));
    match watching {
        Ok(watching) => app.assistant = watching.flatten(),
        Err(error) => app.status = Some((format!("Assistant off: {error}"), true)),
    }
    if let Some(text) = whats_new::check() {
        app.notice(text);
    }
    let mut idle = Idle::new(idle_minutes);
    ratatui::run(|terminal| {
        execute!(io::stdout(), EnableMouseCapture)?;
        let result = event_loop(terminal, &mut app, &mut idle);
        execute!(io::stdout(), DisableMouseCapture)?;
        result
    })
}
