use super::actions;
use crate::Result;
use crate::config::{self, Notion};
use crate::git::{self, Worktree};
use crate::notion::{self, Ticket};
use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::widgets::ListState;
use std::iter;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const DOUBLE_CLICK: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, PartialEq)]
pub enum Panel {
    Notion,
    Worktrees,
}

impl Panel {
    pub fn index(self) -> usize {
        match self {
            Panel::Notion => 0,
            Panel::Worktrees => 1,
        }
    }
}

pub enum Row {
    Heading(String),
    Error(String),
    Ticket(Ticket),
}

pub enum Modal {
    Confirm {
        question: String,
        worktree: Worktree,
        force: bool,
    },
    Input {
        title: String,
        text: String,
        ticket: Option<Ticket>,
    },
}

#[derive(Default)]
pub struct Areas {
    pub panels: [Rect; 2],
    pub yes: Rect,
    pub no: Rect,
}

pub struct App {
    notion: Option<Notion>,
    titles: Vec<String>,
    zed_tasks: Option<PathBuf>,
    pub panel: Panel,
    pub rows: Vec<Row>,
    pub worktrees: Result<Vec<Worktree>, String>,
    pub states: [ListState; 2],
    pub modal: Option<Modal>,
    pub status: Option<(String, bool)>,
    pub areas: Areas,
    last_click: Option<(Instant, Panel, usize)>,
    pub quit: bool,
}

fn rows(notion: Option<&Notion>, titles: &[String]) -> Vec<Row> {
    if notion.is_some_and(Notion::is_off) {
        return vec![Row::Heading("Notion is off for this project.".to_owned())];
    }
    notion.map_or_else(
        || {
            vec![Row::Error(format!(
                "No Notion settings: run `rexomp setup`, or add a [notion] section to {}.",
                config::path().map_or_else(
                    |_| "your config".to_owned(),
                    |path| path.display().to_string()
                )
            ))]
        },
        |notion| {
            titles
                .iter()
                .zip(notion::tickets(notion))
                .flat_map(|(title, tickets)| {
                    iter::once(Row::Heading(title.clone())).chain(tickets.map_or_else(
                        |error| vec![Row::Error(error.to_string())],
                        |tickets| tickets.into_iter().map(Row::Ticket).collect(),
                    ))
                })
                .collect()
        },
    )
}

impl App {
    pub fn new(notion: Option<Notion>, zed_tasks: Option<PathBuf>) -> App {
        App {
            titles: notion.as_ref().map(notion::titles).unwrap_or_default(),
            notion,
            zed_tasks,
            panel: Panel::Worktrees,
            rows: Vec::new(),
            worktrees: Ok(Vec::new()),
            states: Default::default(),
            modal: None,
            status: None,
            areas: Areas::default(),
            last_click: None,
            quit: false,
        }
    }

    pub fn ticket(&self) -> Option<&Ticket> {
        match self.rows.get(self.states[0].selected()?)? {
            Row::Ticket(ticket) => Some(ticket),
            _ => None,
        }
    }

    pub fn worktree(&self) -> Option<&Worktree> {
        self.worktrees
            .as_ref()
            .ok()?
            .get(self.states[1].selected()?)
    }

    pub fn main_selected(&self) -> bool {
        self.states[1].selected() == Some(0)
    }

    fn selectable(&self, panel: Panel) -> Vec<usize> {
        match panel {
            Panel::Notion => self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, row)| matches!(row, Row::Ticket(_)))
                .map(|(index, _)| index)
                .collect(),
            Panel::Worktrees => (0..self.worktrees.as_ref().map_or(0, Vec::len)).collect(),
        }
    }

    fn nearest(&self, panel: Panel, previous: Option<usize>) -> Option<usize> {
        let items = self.selectable(panel);
        items
            .iter()
            .rev()
            .find(|&&item| previous.is_some_and(|previous| item <= previous))
            .or(items.first())
            .copied()
    }

    pub fn refresh(&mut self) {
        let ticket = self.ticket().map(|ticket| ticket.id.clone());
        let worktree = self.worktree().map(|worktree| worktree.path.clone());
        let previous = self.states.each_ref().map(ListState::selected);
        self.rows = rows(self.notion.as_ref(), &self.titles);
        self.worktrees = git::worktrees().map_err(|error| error.to_string());
        let ticket_index = ticket
            .and_then(|id| {
                self.rows
                    .iter()
                    .position(|row| matches!(row, Row::Ticket(found) if found.id == id))
            })
            .or_else(|| self.nearest(Panel::Notion, previous[0]));
        let worktree_index = worktree
            .and_then(|path| {
                self.worktrees
                    .as_ref()
                    .ok()?
                    .iter()
                    .position(|found| found.path == path)
            })
            .or_else(|| self.nearest(Panel::Worktrees, previous[1]));
        self.states[0].select(ticket_index);
        self.states[1].select(worktree_index);
    }

    fn step(&mut self, delta: isize) {
        let items = self.selectable(self.panel);
        let state = &mut self.states[self.panel.index()];
        let current = state
            .selected()
            .and_then(|selected| items.iter().position(|&item| item == selected))
            .unwrap_or(0);
        let next = current
            .saturating_add_signed(delta)
            .min(items.len().saturating_sub(1));
        state.select(items.get(next).copied());
    }

    fn report(&mut self, result: Result<String>) {
        self.status = Some(result.map_or_else(
            |error| (error.to_string(), true),
            |message| (message, false),
        ));
    }

    fn activate(&mut self) {
        let result = match self.panel {
            Panel::Notion => self.ticket().map(actions::open_ticket),
            Panel::Worktrees => self.worktree().map(actions::open_worktree),
        };
        if let Some(result) = result {
            self.report(result);
        }
    }

    fn ask_remove(&mut self) {
        if self.main_selected() {
            return;
        }
        self.modal = self.worktree().cloned().map(|worktree| Modal::Confirm {
            question: actions::remove_question(&worktree),
            worktree,
            force: false,
        });
    }

    fn remove(&mut self, worktree: Worktree, force: bool) {
        match actions::remove(&worktree, force) {
            Err(error) if !force => {
                self.status = Some((error.to_string(), true));
                self.modal = Some(Modal::Confirm {
                    question: "Force remove? Uncommitted changes will be lost".to_owned(),
                    worktree,
                    force: true,
                });
            }
            result => self.report(result),
        }
        self.refresh();
    }

    fn create(&mut self, branch: &str, ticket: Option<&Ticket>) {
        if branch.trim().is_empty() {
            return;
        }
        let result = actions::new_worktree(branch.trim(), self.zed_tasks.as_deref(), ticket);
        self.report(result);
        self.refresh();
    }

    pub fn key(&mut self, key: KeyEvent) {
        if !key.is_press() {
            return;
        }
        match self.modal.take() {
            Some(modal) => self.modal_key(modal, key.code),
            None => self.panel_key(key.code),
        }
    }

    fn modal_key(&mut self, modal: Modal, code: KeyCode) {
        match modal {
            Modal::Confirm {
                question,
                worktree,
                force,
            } => match code {
                KeyCode::Char('y' | 'Y') => self.remove(worktree, force),
                KeyCode::Char('n' | 'N') | KeyCode::Esc | KeyCode::Enter => {}
                _ => {
                    self.modal = Some(Modal::Confirm {
                        question,
                        worktree,
                        force,
                    })
                }
            },
            Modal::Input {
                title,
                mut text,
                ticket,
            } => match code {
                KeyCode::Enter => self.create(&text, ticket.as_ref()),
                KeyCode::Esc => {}
                _ => {
                    match code {
                        KeyCode::Backspace => {
                            text.pop();
                        }
                        KeyCode::Char(character) => text.push(character),
                        _ => {}
                    }
                    self.modal = Some(Modal::Input {
                        title,
                        text,
                        ticket,
                    });
                }
            },
        }
    }

    fn panel_key(&mut self, code: KeyCode) {
        match (code, self.panel) {
            (KeyCode::Char('q'), _) => self.quit = true,
            (KeyCode::Tab | KeyCode::BackTab, Panel::Notion) => self.panel = Panel::Worktrees,
            (KeyCode::Tab | KeyCode::BackTab, Panel::Worktrees) => self.panel = Panel::Notion,
            (KeyCode::Up | KeyCode::Char('k'), _) => self.step(-1),
            (KeyCode::Down | KeyCode::Char('j'), _) => self.step(1),
            (KeyCode::Enter, _) => self.activate(),
            (KeyCode::Char('n'), Panel::Worktrees) => {
                self.modal = Some(Modal::Input {
                    title: "New worktree branch".to_owned(),
                    text: String::new(),
                    ticket: None,
                })
            }
            (KeyCode::Char('d'), Panel::Worktrees) => self.ask_remove(),
            (KeyCode::Char('w'), Panel::Notion) => {
                self.modal = self.ticket().cloned().map(|ticket| Modal::Input {
                    title: "Branch for this ticket".to_owned(),
                    text: actions::slug(&ticket.title),
                    ticket: Some(ticket),
                })
            }
            _ => {}
        }
    }

    pub fn mouse(&mut self, mouse: MouseEvent) {
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.click(Position::new(mouse.column, mouse.row))
            }
            MouseEventKind::ScrollUp if self.modal.is_none() => self.step(-1),
            MouseEventKind::ScrollDown if self.modal.is_none() => self.step(1),
            _ => {}
        }
    }

    fn click(&mut self, at: Position) {
        if let Some(modal) = self.modal.take() {
            match modal {
                Modal::Confirm {
                    worktree, force, ..
                } if self.areas.yes.contains(at) => self.remove(worktree, force),
                Modal::Confirm { .. } if self.areas.no.contains(at) => {}
                modal => self.modal = Some(modal),
            }
            return;
        }
        let Some((panel, area)) = [Panel::Notion, Panel::Worktrees]
            .into_iter()
            .map(|panel| (panel, self.areas.panels[panel.index()]))
            .find(|(_, area)| area.contains(at))
        else {
            return;
        };
        self.panel = panel;
        if at.y <= area.y {
            return;
        }
        let row = self.states[panel.index()].offset() + usize::from(at.y - area.y - 1);
        if !self.selectable(panel).contains(&row) {
            return;
        }
        self.states[panel.index()].select(Some(row));
        let now = Instant::now();
        let double = self.last_click.is_some_and(|(time, clicked, index)| {
            clicked == panel && index == row && now.duration_since(time) < DOUBLE_CLICK
        });
        self.last_click = Some((now, panel, row));
        if double {
            self.activate();
        }
    }
}
