mod summary;
mod view;

use crate::github::{self, Pr};
use crate::{Result, ui};
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, MouseButton, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Position, Rect};
use ratatui::text::Line;
use ratatui::widgets::ListState;
use std::io;
use std::time::{Duration, Instant};
use summary::Summary;

const REFRESH: Duration = Duration::from_secs(2);
const PR_REFRESH: Duration = Duration::from_secs(30);

pub enum Row {
    Text(Line<'static>),
    File(Line<'static>, String),
}

pub struct App {
    editor: String,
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
    fn files(&self) -> Vec<usize> {
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| matches!(row, Row::File(..)))
            .map(|(index, _)| index)
            .collect()
    }

    fn file(&self) -> Option<&str> {
        match self.rows.get(self.state.selected()?)? {
            Row::File(_, path) => Some(path),
            Row::Text(_) => None,
        }
    }

    fn refresh(&mut self) {
        let selected = self.file().map(str::to_owned);
        let previous = self.state.selected();
        self.summary = summary::load().map_err(|error| error.to_string());
        self.rows = view::rows(&self.summary);
        let index = selected
            .and_then(|path| {
                self.rows
                    .iter()
                    .position(|row| matches!(row, Row::File(_, found) if *found == path))
            })
            .or_else(|| ui::nearest(&self.files(), previous));
        self.state.select(index);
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
            KeyCode::Enter => self.file().map(|file| {
                let path = root.join(file);
                ui::edit(&self.editor, &path.to_string_lossy()).map(|()| format!("Opened {file}"))
            }),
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
        let files = self.files();
        ui::step(&mut self.state, &files, delta);
    }

    fn key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('q') => self.quit = true,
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
            && self.files().contains(&row)
        {
            self.state.select(Some(row));
            self.action(KeyCode::Enter);
        }
    }
}

fn event_loop(terminal: &mut DefaultTerminal, app: &mut App) -> Result<()> {
    while !app.quit {
        app.refresh();
        let deadline = Instant::now() + REFRESH;
        while !app.quit
            && let Some(timeout) = deadline.checked_duration_since(Instant::now())
        {
            terminal.draw(|frame| view::draw(frame, app))?;
            if event::poll(timeout)? {
                match event::read()? {
                    Event::Key(key) if key.is_press() => app.key(key.code),
                    Event::Mouse(mouse) => match mouse.kind {
                        MouseEventKind::Down(MouseButton::Left) => {
                            app.click(Position::new(mouse.column, mouse.row))
                        }
                        MouseEventKind::ScrollUp => app.step(-1),
                        MouseEventKind::ScrollDown => app.step(1),
                        _ => {}
                    },
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

pub fn run(editor: String) -> Result<()> {
    let mut app = App {
        editor,
        summary: Err(String::new()),
        rows: Vec::new(),
        state: ListState::default(),
        pr: None,
        pr_checked: None,
        status: None,
        buttons: Vec::new(),
        list: Rect::default(),
        quit: false,
    };
    ratatui::run(|terminal| {
        execute!(io::stdout(), EnableMouseCapture)?;
        let result = event_loop(terminal, &mut app);
        execute!(io::stdout(), DisableMouseCapture)?;
        result
    })
}
