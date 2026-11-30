mod summary;
mod view;

use crate::button::{self, Theme};
use crate::config::Tasks;
use crate::github::{self, Pr};
use crate::screensaver::Idle;
use crate::zed::Task;
use crate::{Result, git, tasks, ui};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, MouseButton, MouseEvent,
    MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Position, Rect};
use ratatui::text::Line;
use ratatui::widgets::ListState;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use summary::Summary;

const REFRESH: Duration = Duration::from_secs(2);
const PR_REFRESH: Duration = Duration::from_secs(30);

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
    buttons: Vec<(Rect, KeyCode)>,
    list: Rect,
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
        self.rows = view::rows(&self.summary, &self.tasks, &self.filter);
        let index = selected
            .and_then(|key| {
                self.rows
                    .iter()
                    .position(|row| row.key() == Some(key.clone()))
            })
            .or_else(|| ui::nearest(&self.selectable(), previous));
        self.state.select(index);
    }

    fn refresh(&mut self) {
        self.summary = summary::load().map_err(|error| error.to_string());
        self.rebuild();
        if self
            .pr_checked
            .is_none_or(|checked| checked.elapsed() >= PR_REFRESH)
        {
            self.pr_checked = Some(Instant::now());
            self.pr = self
                .summary
                .as_ref()
                .ok()
                .and_then(|summary| github::pr(&summary.status.branch));
        }
    }

    fn report(&mut self, result: Result<String>) {
        self.status = Some(result.map_or_else(
            |error| (error.to_string(), true),
            |message| (message, false),
        ));
    }

    fn run_task(&self, index: usize, root: &str) -> Option<Result<String>> {
        self.tasks
            .get(index)
            .map(|task| tasks::run(task, &self.main, root))
    }

    fn pinned_index(&self, digit: char) -> Option<usize> {
        let name = self
            .pinned
            .get(digit.to_digit(10)?.checked_sub(1)? as usize)?;
        self.tasks.iter().position(|task| task.name() == name)
    }

    fn action(&mut self, code: KeyCode) {
        let Ok(summary) = &self.summary else {
            return;
        };
        let root = summary.root.clone();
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
                Some(Row::Task(_, index)) => self.run_task(*index, &root.to_string_lossy()),
                _ => None,
            },
            KeyCode::Char(digit @ '1'..='9') => self
                .pinned_index(digit)
                .and_then(|index| self.run_task(index, &root.to_string_lossy())),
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
        let items = self.selectable();
        ui::step(&mut self.state, &items, delta);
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
            KeyCode::Up | KeyCode::Char('k') => self.step(-1),
            KeyCode::Down | KeyCode::Char('j') => self.step(1),
            code => self.action(code),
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
        MouseEventKind::Moved => app.hover = Some(at),
        MouseEventKind::Down(MouseButton::Left) => app.click(at),
        MouseEventKind::ScrollUp => app.step(-1),
        MouseEventKind::ScrollDown => app.step(1),
        _ => {}
    }
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App, idle: &mut Idle) -> Result<()> {
    while !app.quit {
        app.refresh();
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
                terminal.draw(|frame| view::draw(frame, app))?;
                app.pointer();
            }
            if event::poll(idle.wait(deadline))? {
                match event::read()? {
                    Event::Key(_) | Event::Mouse(_) if idle.input() => {}
                    Event::Key(key) if key.is_press() => app.key(key.code),
                    Event::Mouse(event) => mouse(app, event),
                    Event::Resize(..) => idle.stop(),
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
        buttons: Vec::new(),
        list: Rect::default(),
        quit: false,
    };
    let mut idle = Idle::new(idle_minutes);
    ratatui::run(|terminal| {
        execute!(io::stdout(), EnableMouseCapture)?;
        let result = event_loop(terminal, &mut app, &mut idle);
        execute!(io::stdout(), DisableMouseCapture)?;
        result
    })
}
