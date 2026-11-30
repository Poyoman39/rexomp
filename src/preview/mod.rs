mod actions;
mod app;
mod view;
mod worker;

use crate::assistant::Assistant;
use crate::button::Theme;
use crate::config::{self, Github, Notion};
use crate::screensaver::Idle;
use crate::{Result, assistant, whats_new};
use app::App;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture, Event,
};
use ratatui::crossterm::execute;
use std::io;
use std::iter;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};
use worker::Message;

const SPINNER: Duration = Duration::from_millis(100);
const MESSAGES: Duration = Duration::from_millis(250);

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App, idle: &mut Idle) -> Result<()> {
    while !app.quit {
        app.refresh();
        let deadline = Instant::now() + refresh();
        while !app.quit && Instant::now() < deadline {
            app.receive();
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
            let wait = idle
                .wait(deadline)
                .min(if app.pending() { SPINNER } else { MESSAGES });
            if event::poll(wait)? {
                match event::read()? {
                    Event::Key(_) | Event::Mouse(_) if idle.input() => {}
                    Event::Key(key) => app.key(key),
                    Event::Mouse(mouse) => app.mouse(mouse),
                    Event::Resize(..) => idle.stop(),
                    Event::FocusGained => app.focused = true,
                    Event::FocusLost => {
                        app.focused = false;
                        app.hover = None;
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

fn watch(assistant: Assistant, sender: Sender<Message>) {
    thread::spawn(move || {
        let mut assistant = assistant;
        iter::repeat_with(|| {
            let errors = assistant.tick();
            sender
                .send(Message::Assistant {
                    events: assistant.events.clone(),
                    errors,
                })
                .is_ok()
        })
        .take_while(|sent| *sent)
        .for_each(|_| thread::sleep(refresh()));
    });
}

fn refresh() -> Duration {
    Duration::from_secs(config::tuning().preview.refresh_seconds)
}

pub fn run(
    notion: Option<Notion>,
    github: Option<Github>,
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
    let mut app = App::new(notion, github, zed_tasks, editor, theme);
    app.status = warning.map(|warning| (warning, true));
    match watching.map(Option::flatten) {
        Ok(Some(watching)) => {
            app.assistant = Some(Vec::new());
            watch(watching, app.sender());
        }
        Ok(None) => {}
        Err(error) => app.status = Some((format!("Assistant off: {error}"), true)),
    }
    let sender = app.sender();
    thread::spawn(move || {
        if let Some(text) = whats_new::check() {
            let _ = sender.send(Message::Notice(text));
        }
    });
    let mut idle = Idle::new(idle_minutes);
    ratatui::run(|terminal| {
        execute!(io::stdout(), EnableMouseCapture, EnableFocusChange)?;
        let result = event_loop(terminal, &mut app, &mut idle);
        execute!(io::stdout(), DisableMouseCapture, DisableFocusChange)?;
        result
    })
}
