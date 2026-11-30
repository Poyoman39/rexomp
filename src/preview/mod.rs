mod actions;
mod app;
mod view;

use crate::button::Theme;
use crate::config::{self, Notion};
use crate::{Result, assistant, whats_new};
use app::App;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event};
use ratatui::crossterm::execute;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_secs(5);

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App) -> Result<()> {
    while !app.quit {
        app.refresh();
        app.assist();
        let deadline = Instant::now() + REFRESH;
        while !app.quit
            && let Some(timeout) = deadline.checked_duration_since(Instant::now())
        {
            app.update_extras();
            terminal.draw(|frame| view::draw(frame, app))?;
            app.pointer();
            if event::poll(timeout)? {
                match event::read()? {
                    Event::Key(key) => app.key(key),
                    Event::Mouse(mouse) => app.mouse(mouse),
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
    ratatui::run(|terminal| {
        execute!(io::stdout(), EnableMouseCapture)?;
        let result = event_loop(terminal, &mut app);
        execute!(io::stdout(), DisableMouseCapture)?;
        result
    })
}
