mod summary;
mod view;

use crate::button::{self, Theme};
use crate::config::Tasks;
use crate::github::{self, Pr};
use crate::ui::{Focus, Nav, Screen, Zone};
use crate::zed::Task;
use crate::{Result, config, git, prompts, rex, tasks, ui, worktree};
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::text::Line;
use ratatui::widgets::ListState;
use std::env;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};
use summary::Summary;

pub enum Row {
    Text(Line<'static>),
    File(Line<'static>, String),
    Screenshot(Line<'static>, PathBuf),
    Task(Line<'static>, usize),
}

impl Row {
    fn key(&self) -> Option<String> {
        match self {
            Row::Text(_) => None,
            Row::File(_, path) => Some(format!("file:{path}")),
            Row::Screenshot(_, path) => Some(format!("screenshot:{}", path.display())),
            Row::Task(_, index) => Some(format!("task:{index}")),
        }
    }
}

enum Message {
    Summary(Box<Result<Summary, String>>),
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
    pr_known: bool,
    pr_checked: Option<Instant>,
    status: Option<(String, bool)>,
    busy: Option<String>,
    loading: bool,
    sender: Sender<Message>,
    receiver: Receiver<Message>,
    buttons: Vec<(Rect, KeyCode)>,
    confirm: Option<String>,
    yes: Rect,
    no: Rect,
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

    fn refresh(&mut self) {
        if !self.loading {
            self.loading = true;
            ui::spawn(&self.sender, || {
                Message::Summary(Box::new(summary::load().map_err(|error| error.to_string())))
            });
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
            ui::spawn(&self.sender, move || Message::Pr(github::pr(&branch)));
        }
    }

    fn receive(&mut self) {
        let messages: Vec<Message> = self.receiver.try_iter().collect();
        messages.into_iter().for_each(|message| match message {
            Message::Summary(summary) => {
                self.loading = false;
                self.summary = *summary;
                self.rebuild();
            }
            Message::Pr(pr) => {
                self.pr = pr;
                self.pr_known = true;
            }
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
        ui::spawn(&self.sender, move || {
            Message::Done(tasks::run(&task, &main, &root).map_err(|error| error.to_string()))
        });
    }

    fn rebase(&mut self) {
        let Some(main) = self
            .summary
            .as_ref()
            .ok()
            .filter(|summary| summary.behind > 0)
            .and_then(|summary| summary.main.clone())
        else {
            return;
        };
        self.busy = Some("Asking the agent to rebase".to_owned());
        ui::spawn(&self.sender, move || {
            Message::Done(ask_rebase(&main).map_err(|error| error.to_string()))
        });
    }

    fn ask(&mut self, busy: &str, text: &'static str, done: &'static str) {
        self.busy = Some(busy.to_owned());
        ui::spawn(&self.sender, move || {
            Message::Done(
                ask_agent(text)
                    .map(|()| done.to_owned())
                    .map_err(|error| error.to_string()),
            )
        });
    }

    fn ask_delete(&mut self) {
        self.confirm = self.summary.as_ref().ok().map(|summary| {
            format!(
                "Delete the worktree and the local branch {}, then close this tab?",
                summary.status.branch
            )
        });
    }

    fn delete(&mut self) {
        let Ok(summary) = &self.summary else {
            return;
        };
        let root = self.main.clone();
        let path = summary.root.to_string_lossy().into_owned();
        let branch = summary.status.branch.clone();
        let main = summary.main.clone();
        self.busy = Some(format!("Deleting {branch}"));
        ui::spawn(&self.sender, move || {
            Message::Done(
                delete(&root, &path, &branch, main.as_deref()).map_err(|error| error.to_string()),
            )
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
        match code {
            KeyCode::Char('b') => return self.rebase(),
            KeyCode::Char('f') => {
                return self.ask(
                    "Asking the agent to finish",
                    prompts::FINISH,
                    "Asked the agent to finish",
                );
            }
            KeyCode::Char('p') if self.pr_known && self.pr.is_none() => {
                return self.ask(
                    "Asking the agent to open a pull request",
                    prompts::CREATE_PR,
                    "Asked the agent to open a pull request",
                );
            }
            KeyCode::Char('d') => return self.ask_delete(),
            _ => {}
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
                Some(Row::Screenshot(_, path)) => Some(
                    ui::open(&path.to_string_lossy())
                        .map(|()| format!("Opened {}", path.display())),
                ),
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
                (1, row) => matches!(row, Row::File(..) | Row::Screenshot(..)),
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
        if let Some(question) = self.confirm.take() {
            return match ui::answer(code) {
                Some(true) => self.delete(),
                Some(false) => {}
                None => self.confirm = Some(question),
            };
        }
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
        if let Some(question) = self.confirm.take() {
            if self.yes.contains(at) {
                self.delete();
            } else if !self.no.contains(at) {
                self.confirm = Some(question);
            }
            return;
        }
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
        let over = self.hover.is_some_and(|at| match self.confirm {
            Some(_) => self.yes.contains(at) || self.no.contains(at),
            None => self.buttons.iter().any(|(area, _)| area.contains(at)),
        });
        if over != self.pointer {
            self.pointer = over;
            button::pointer(over);
        }
    }
}

impl Screen for App {
    fn is_quit(&self) -> bool {
        self.quit
    }

    fn start_refresh(&mut self) {
        self.refresh();
    }

    fn get_refresh_interval(&self) -> Duration {
        Duration::from_secs(config::tuning().work.refresh_seconds)
    }

    fn receive_messages(&mut self) {
        self.receive();
    }

    fn draw_frame(&mut self, frame: &mut Frame) {
        view::draw(frame, self);
    }

    fn update_pointer(&mut self) {
        self.pointer();
    }

    fn is_pending(&self) -> bool {
        self.busy.is_some()
    }

    fn handle_key(&mut self, key: KeyEvent) {
        if key.is_press() {
            self.key(key.code);
        }
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) {
        let at = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::Moved => self.hover = self.focused.then_some(at),
            MouseEventKind::Down(MouseButton::Left) => self.click(at),
            MouseEventKind::ScrollUp => self.step(-1),
            MouseEventKind::ScrollDown => self.step(1),
            _ => {}
        }
    }

    fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
        if !focused {
            self.hover = None;
        }
    }
}

fn window(blocks: &[rex::Block]) -> Option<String> {
    env::var("REX_BLOCK").ok().and_then(|here| {
        blocks
            .iter()
            .find(|block| block.block_id == here)
            .map(|block| block.window_id.clone())
    })
}

fn ask_rebase(main: &str) -> Result<String> {
    let blocks = rex::blocks()?;
    worktree::ask_rebase(&blocks, window(&blocks).as_deref(), main)
}

fn ask_agent(text: &str) -> Result<()> {
    let blocks = rex::blocks()?;
    worktree::ask_agent(&blocks, window(&blocks).as_deref(), text)
}

fn delete(root: &Path, path: &str, branch: &str, main: Option<&str>) -> Result<String> {
    if let Some(reason) = worktree::get_keep_reason(path, main) {
        return Err(format!("Not deleted: {reason}").into());
    }
    let window = window(&rex::blocks()?).ok_or("No Rex tab found for this pane")?;
    git::remove_worktree(root, path, false)?;
    git::delete_branch(root, branch)?;
    rex::close_window(&window)?;
    Ok(format!("Deleted {branch}"))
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
        pr_known: false,
        pr_checked: None,
        status: warning.or(theme_warning).map(|warning| (warning, true)),
        busy: None,
        loading: false,
        sender,
        receiver,
        buttons: Vec::new(),
        confirm: None,
        yes: Rect::default(),
        no: Rect::default(),
        list: Rect::default(),
        focus: Focus::default(),
        focused: true,
        quit: false,
    };
    ui::run_screen(&mut app, idle_minutes)
}
