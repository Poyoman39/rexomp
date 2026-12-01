mod actions;
mod app;
mod cache;
mod view;
mod worker;

use crate::assistant::Assistant;
use crate::button::Theme;
use crate::config::{self, Github, Notion};
use crate::ui::{self, Screen};
use crate::{Result, assistant, whats_new};
use app::App;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyEvent, MouseEvent};
use std::iter;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;
use worker::Message;

impl Screen for App {
    fn is_quit(&self) -> bool {
        self.quit
    }

    fn start_refresh(&mut self) {
        self.refresh();
    }

    fn get_refresh_interval(&self) -> Duration {
        refresh()
    }

    fn receive_messages(&mut self) {
        self.receive();
    }

    fn prepare_frame(&mut self) {
        self.update_extras();
    }

    fn draw_frame(&mut self, frame: &mut Frame) {
        view::draw(frame, self);
    }

    fn update_pointer(&mut self) {
        self.pointer();
    }

    fn is_pending(&self) -> bool {
        self.pending()
    }

    fn handle_key(&mut self, key: KeyEvent) {
        self.key(key);
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) {
        self.mouse(mouse);
    }

    fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
        if !focused {
            self.hover = None;
        }
    }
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
    templates: Vec<config::Template>,
    (theme, warning): (Theme, Option<String>),
    assistant: Option<config::Assistant>,
) -> Result<()> {
    let watching = assistant
        .as_ref()
        .map(|assistant| assistant::new(assistant, notion.as_ref()))
        .transpose();
    let mut app = App::new(notion, github, zed_tasks, editor, templates, theme);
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
    ui::run_screen(&mut app, config::tuning().screensaver.idle_minutes)
}
