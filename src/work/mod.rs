mod summary;
mod view;

use crate::button::{self, Theme};
use crate::config::Tasks;
use crate::github::{self, Pr};
use crate::screensaver::Idle;
use crate::ui::{Focus, Nav, Zone};
use crate::zed::Task;
use crate::{Result, config, git, tasks, ui};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableFocusChange, DisableMouseCapture, EnableFocusChange, EnableMouseCapture, Event,
    KeyCode, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Position, Rect};
use ratatui::text::Line;
use ratatui::widgets::ListState;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};
use summary::Summary;

pub enum Row {
    Text(Line<'static>),
    File(Line<'static>, String),
    Task(Line<'static>, usize),
}

impl Row {
    fn key(&self) -> Option<String> {
        match self {
            Row::Text(_) => None,
            Row::File(_, path) => Some(format!("file:{path}")),
            Row::Task(_, index) => Some(format!("task:{index}")),
        }
    }
}

enum Message {
    Summary(Result<Summary, String>),
    Pr(Option<Pr>),
    Done(Result<String, String>),
}

pub struct App {
    editor: String,
    theme: Theme,
    hover: Option<Position>,
    pointer: bool,
    main: PathBuf,
    tasks: Vec<Task>,
    pinned: Vec<String>,
    filter: String,
    typing: bool,
    summary: Result<Summary, String>,
    rows: Vec<Row>,
    state: ListState,
    pr: Option<Pr>,
    pr_checked: Option<Instant>,
    status: Option<(String, bool)>,
    busy: Option<String>,
    loading: bool,
    sender: Sender<Message>,
    receiver: Receiver<Message>,
    buttons: Vec<(Rect, KeyCode)>,
    list: Rect,
    focus: Focus,
    focused: bool,
    quit: bool,
}

impl App {
    fn selectable(&self) -> Vec<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.key().is_some())
            .map(|(index, _)| index)
            .collect()
    }

    fn selected(&self) -> Option<&Row> {
        self.rows.get(self.state.selected()?)
    }

    fn rebuild(&mut self) {
        let selected = self.selected().and_then(Row::key);
        let previous = self.state.selected();
        self.rows = view::rows(&self.summary, &self.tasks, &self.filter, self.theme.icons());
        let index = selected
            .and_then(|key| {
                self.rows
                    .iter()
                    .position(|row| row.key() == Some(key.clone()))
            })
            .or_else(|| ui::nearest(&self.selectable(), previous));
        self.state.select(index);
    }

    fn spawn(&self, job: impl FnOnce() -> Message + Send + 'static) {
        let sender = self.sender.clone();
        thread::spawn(move || {
            let _ = sender.send(job());
        });
    }

    fn refresh(&mut self) {
        if !self.loading {
            self.loading = true;
            self.spawn(|| Message::Summary(summary::load().map_err(|error| error.to_string())));
        }
        let branch = self
            .summary
            .as_ref()
            .ok()
            .map(|summary| summary.status.branch.clone());
        if let Some(branch) = branch
            && self.pr_checked.is_none_or(|checked| {
                checked.elapsed() >= Duration::from_secs(config::tuning().work.pr_cache_seconds)
            })
        {
            self.pr_checked = Some(Instant::now());
            self.spawn(move || Message::Pr(github::pr(&branch)));
        }
    }

    fn receive(&mut self) {
        let messages: Vec<Message> = self.receiver.try_iter().collect();
        messages.into_iter().for_each(|message| match message {
            Message::Summary(summary) => {
                self.loading = false;
                self.summary = summary;
                self.rebuild();
            }
            Message::Pr(pr) => self.pr = pr,
            Message::Done(result) => {
                self.busy = None;
                self.status =
                    Some(result.map_or_else(|error| (error, true), |message| (message, false)));
            }
        });
    }

    fn report(&mut self, result: Result<String>) {
        self.status = Some(result.map_or_else(
            |error| (error.to_string(), true),
            |message| (message, false),
        ));
    }

    fn run_task(&mut self, index: usize, root: &str) {
        let Some(task) = self.tasks.get(index).cloned() else {
            return;
        };
        let (main, root) = (self.main.clone(), root.to_owned());
        self.busy = Some(format!("Starting {}", task.name()));
        self.spawn(move || {
            Message::Done(tasks::run(&task, &main, &root).map_err(|error| error.to_string()))
        });
    }

    fn pinned_index(&self, digit: char) -> Option<usize> {
        let name = self
            .pinned
            .get(digit.to_digit(10)?.checked_sub(1)? as usize)?;
        self.tasks.iter().position(|task| task.name() == name)
    }

    fn action(&mut self, code: KeyCode) {
        let Some(root) = self
            .summary
            .as_ref()
            .ok()
            .map(|summary| summary.root.clone())
        else {
            return;
        };
        let task = match code {
            KeyCode::Enter => match self.selected() {
                Some(Row::Task(_, index)) => Some(*index),
                _ => None,
            },
            KeyCode::Char(digit @ '1'..='9') => self.pinned_index(digit),
            _ => None,
        };
        if let Some(index) = task {
            self.run_task(index, &root.to_string_lossy());
            return;
        }
        let Ok(summary) = &self.summary else {
            return;
        };
        let result = match code {
            KeyCode::Char('e') => Some(
                ui::edit(&self.editor, &root.to_string_lossy())
                    .map(|()| format!("Opened {} in {}", root.display(), self.editor)),
            ),
            KeyCode::Enter => match self.selected() {
                Some(Row::File(_, file)) => {
                    let path = root.join(file);
                    Some(
                        ui::edit(&self.editor, &path.to_string_lossy())
                            .map(|()| format!("Opened {file}")),
                    )
                }
                _ => None,
            },
            KeyCode::Char('t') => summary
                .ticket
                .clone()
                .map(|ticket| ui::open(&ticket).map(|()| "Opened the ticket".to_owned())),
            KeyCode::Char('p') => self
                .pr
                .as_ref()
                .map(|pr| ui::open(&pr.url).map(|()| format!("Opened PR #{}", pr.number))),
            _ => None,
        };
        if let Some(result) = result {
            self.report(result);
        }
    }

    fn step(&mut self, delta: isize) {
        let items = self.zone_rows(self.focus.zone);
        ui::step(&mut self.state, &items, delta);
    }

    fn zone_rows(&self, zone: usize) -> Vec<usize> {
        self.selectable()
            .into_iter()
            .filter(|&index| match (zone, &self.rows[index]) {
                (1, row) => matches!(row, Row::File(..)),
                (2, row) => matches!(row, Row::Task(..)),
                _ => true,
            })
            .collect()
    }

    fn ring(&self) -> [Zone; 3] {
        [
            Zone::Buttons(view::buttons(self).len()),
            Zone::List,
            Zone::List,
        ]
    }

    fn zone(&self) -> Zone {
        self.ring()[self.focus.zone.min(2)]
    }

    fn navigate(&mut self, code: KeyCode) {
        let ring = self.ring();
        match self.focus.key(&ring, code) {
            Nav::Moved => {
                let items = self.zone_rows(self.focus.zone);
                if self.focus.zone > 0
                    && !self
                        .state
                        .selected()
                        .is_some_and(|selected| items.contains(&selected))
                {
                    self.state.select(items.first().copied());
                }
            }
            Nav::Step(delta) => self.step(delta),
            Nav::Open => self.action(KeyCode::Enter),
            Nav::Press(index) => {
                if let Some(button) = view::buttons(self).get(index) {
                    self.action(button.key);
                }
            }
            Nav::Shortcut => self.action(code),
        }
    }

    fn filter_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => {
                self.filter.clear();
                self.typing = false;
            }
            KeyCode::Enter => self.typing = false,
            KeyCode::Backspace => {
                self.filter.pop();
            }
            KeyCode::Char(character) => self.filter.push(character),
            _ => {}
        }
        self.rebuild();
    }

    fn key(&mut self, code: KeyCode) {
        if self.typing {
            return self.filter_key(code);
        }
        match code {
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Char('/') => {
                self.typing = true;
                self.filter.clear();
                self.rebuild();
            }
            KeyCode::Esc if !self.filter.is_empty() => {
                self.filter.clear();
                self.rebuild();
            }
            code => self.navigate(code),
        }
    }

    fn click(&mut self, at: Position) {
        if let Some(code) = self
            .buttons
            .iter()
            .find(|(area, _)| area.contains(at))
            .map(|(_, code)| *code)
        {
            return self.action(code);
        }
        if let Some(row) = ui::clicked_row(&self.state, self.list, at.y)
            && self.selectable().contains(&row)
        {
            self.state.select(Some(row));
            self.focus.set(if matches!(self.rows[row], Row::Task(..)) {
                2
            } else {
                1
            });
            self.action(KeyCode::Enter);
        }
    }

    fn pointer(&mut self) {
        let over = self
            .hover
            .is_some_and(|at| self.buttons.iter().any(|(area, _)| area.contains(at)));
        if over != self.pointer {
            self.pointer = over;
            button::pointer(over);
        }
    }
}

fn mouse(app: &mut App, mouse: MouseEvent) {
    let at = Position::new(mouse.column, mouse.row);
    match mouse.kind {
        MouseEventKind::Moved => app.hover = app.focused.then_some(at),
        MouseEventKind::Down(MouseButton::Left) => app.click(at),
        MouseEventKind::ScrollUp => app.step(-1),
        MouseEventKind::ScrollDown => app.step(1),
        _ => {}
    }
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App, idle: &mut Idle) -> Result<()> {
    while !app.quit {
        app.refresh();
        let deadline = Instant::now() + Duration::from_secs(config::tuning().work.refresh_seconds);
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
                terminal.draw(|frame| view::draw(frame, app))?;
                app.pointer();
            }
            let wait = idle
                .wait(deadline)
                .min(Duration::from_millis(if app.busy.is_some() {
                    100
                } else {
                    250
                }));
            if event::poll(wait)? {
                match event::read()? {
                    Event::Key(_) | Event::Mouse(_) if idle.input() => {}
                    Event::Key(key) if key.is_press() => app.key(key.code),
                    Event::Mouse(event) => mouse(app, event),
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

pub fn run(
    editor: String,
    config: Option<Tasks>,
    (theme, theme_warning): (Theme, Option<String>),
    idle_minutes: u64,
) -> Result<()> {
    let config = config.unwrap_or_default();
    let main = git::root()?;
    let (tasks, warning) = tasks::list(&config, &main);
    let (sender, receiver) = mpsc::channel();
    let mut app = App {
        editor,
        theme,
        hover: None,
        pointer: false,
        main,
        tasks,
        pinned: config.pinned,
        filter: String::new(),
        typing: false,
        summary: Err(String::new()),
        rows: Vec::new(),
        state: ListState::default(),
        pr: None,
        pr_checked: None,
        status: warning.or(theme_warning).map(|warning| (warning, true)),
        busy: None,
        loading: false,
        sender,
        receiver,
        buttons: Vec::new(),
        list: Rect::default(),
        focus: Focus::default(),
        focused: true,
        quit: false,
    };
    let mut idle = Idle::new(idle_minutes);
    ratatui::run(|terminal| {
        execute!(io::stdout(), EnableMouseCapture, EnableFocusChange)?;
        let result = event_loop(terminal, &mut app, &mut idle);
        execute!(io::stdout(), DisableMouseCapture, DisableFocusChange)?;
        result
    })
}
