use super::actions;
use super::cache;
use super::worker::{self, Message};
use crate::button::{Button, Kind, Theme};
use crate::config::{self, Github, Notion, Template};
use crate::git::{self, Worktree};
use crate::github::{self, Pr, ReviewRequest, Thread};
use crate::issue::{Issue, Origin};
use crate::notion;
use crate::session::State;
use crate::ui::{Focus, Nav, Zone};
use crate::{ticket, ui, whats_new, worktree};
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Position, Rect};
use ratatui::widgets::ListState;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "entries.rs"]
mod entries;
#[path = "input.rs"]
mod input;
#[path = "issues.rs"]
mod issues;

type LinkedPrs = Mutex<HashMap<String, (Instant, Option<Pr>)>>;

#[derive(Clone, Copy, PartialEq)]
pub enum Panel {
    Issues,
    Worktrees,
}

impl Panel {
    pub fn index(self) -> usize {
        match self {
            Panel::Issues => 0,
            Panel::Worktrees => 1,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub enum Row {
    Heading(String),
    Error(String),
    Empty(String),
    Issue(Issue, Option<Pr>),
    Review(ReviewRequest),
}

impl Row {
    fn get_id(&self) -> Option<&str> {
        match self {
            Row::Issue(issue, _) => Some(&issue.id),
            Row::Review(request) => Some(&request.url),
            Row::Heading(_) | Row::Error(_) | Row::Empty(_) => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub branch: String,
    pub worktree: Option<Worktree>,
    pub tab: Option<String>,
    pub state: Option<State>,
    pub diffstat: Option<String>,
    pub usage: Option<String>,
    pub behind: usize,
    pub task: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub enum WorktreeRow {
    Heading(String),
    Entry(Entry),
}

impl WorktreeRow {
    fn get_entry(&self) -> Option<&Entry> {
        match self {
            WorktreeRow::Entry(entry) => Some(entry),
            WorktreeRow::Heading(_) => None,
        }
    }
}

pub enum Confirmed {
    Remove { worktree: Worktree, force: bool },
    Write(ticket::Plan),
}

pub enum Modal {
    Confirm {
        question: String,
        action: Confirmed,
    },
    Input {
        title: String,
        text: String,
        ticket: Option<Issue>,
    },
    Notice {
        text: String,
        scroll: u16,
    },
}

#[derive(Default)]
pub struct Areas {
    pub panels: [Rect; 2],
    pub lists: [Rect; 2],
    pub buttons: Vec<(Rect, KeyCode)>,
    pub yes: Rect,
    pub no: Rect,
}

struct Extras {
    path: String,
    checked: Instant,
    ticket: Option<String>,
    pr: Option<Pr>,
    threads: Vec<Thread>,
}

pub struct App {
    notion: Option<Notion>,
    github: Option<Github>,
    titles: Vec<String>,
    linked: Arc<LinkedPrs>,
    zed_tasks: Option<PathBuf>,
    editor: String,
    templates: Vec<Template>,
    pub theme: Theme,
    pub hover: Option<Position>,
    pointer: bool,
    extras: Option<Extras>,
    loading_extras: Option<String>,
    refreshing: bool,
    refresh_queued: bool,
    cache: Option<PathBuf>,
    pub loaded: bool,
    pub busy: Option<String>,
    pub removing: HashSet<String>,
    pub assistant: Option<Vec<String>>,
    pub panel: Panel,
    pub rows: Vec<Row>,
    pub worktree_rows: Result<Vec<WorktreeRow>, String>,
    pub states: [ListState; 2],
    pub modal: Option<Modal>,
    pub status: Option<(String, bool)>,
    pub areas: Areas,
    last_click: Option<(Instant, Panel, usize)>,
    sender: Sender<Message>,
    receiver: Receiver<Message>,
    pub focus: Focus,
    pub focused: bool,
    pub quit: bool,
}

fn text(result: crate::Result<String>) -> Result<String, String> {
    result.map_err(|error| error.to_string())
}

fn to_status(result: Result<String, String>) -> (String, bool) {
    result.map_or_else(|error| (error, true), |message| (message, false))
}

impl App {
    pub fn new(
        notion: Option<Notion>,
        github: Option<Github>,
        zed_tasks: Option<PathBuf>,
        editor: String,
        templates: Vec<Template>,
        theme: Theme,
    ) -> App {
        let (sender, receiver) = mpsc::channel();
        let cache = cache::path();
        let cached = cache.as_deref().and_then(cache::read);
        let mut app = App {
            titles: Vec::new(),
            linked: Arc::default(),
            notion,
            github,
            zed_tasks,
            editor,
            templates,
            theme,
            hover: None,
            pointer: false,
            extras: None,
            loading_extras: None,
            refreshing: false,
            refresh_queued: false,
            cache,
            loaded: false,
            busy: None,
            removing: HashSet::new(),
            assistant: None,
            panel: Panel::Worktrees,
            rows: Vec::new(),
            worktree_rows: Ok(Vec::new()),
            states: Default::default(),
            modal: None,
            status: None,
            areas: Areas::default(),
            last_click: None,
            sender,
            receiver,
            focus: Focus::at(Panel::Worktrees.index() * 2),
            focused: true,
            quit: false,
        };
        if let Some((rows, worktree_rows)) = cached {
            app.refreshed(rows, Ok(worktree_rows));
            app.loaded = true;
        }
        app
    }

    pub fn sender(&self) -> Sender<Message> {
        self.sender.clone()
    }

    pub fn pending(&self) -> bool {
        !self.loaded || self.busy.is_some() || !self.removing.is_empty() || self.extras_loading()
    }

    pub fn get_busy_label(&self) -> Option<String> {
        self.busy.clone().or_else(|| {
            (!self.removing.is_empty()).then(|| {
                format!(
                    "Removing {} worktree{}",
                    self.removing.len(),
                    if self.removing.len() == 1 { "" } else { "s" }
                )
            })
        })
    }

    pub fn extras_loading(&self) -> bool {
        self.loading_extras.is_some()
            && self.loading_extras.as_ref() == self.worktree().map(|worktree| &worktree.path)
    }

    pub fn refresh(&mut self) {
        if self.refreshing {
            self.refresh_queued = true;
            return;
        }
        self.refreshing = true;
        let notion = self.notion.clone();
        let github = self.github.clone();
        let titles = self.titles.clone();
        let linked = Arc::clone(&self.linked);
        let cache = self.cache.clone();
        worker::spawn(&self.sender, move || {
            let titles = if titles.is_empty() {
                notion.as_ref().map(notion::titles).unwrap_or_default()
            } else {
                titles
            };
            let rows = issues::rows(notion.as_ref(), github.as_ref(), &titles, &linked);
            let worktree_rows = entries::read_entries().map(entries::group);
            if let (Some(path), Ok(worktree_rows)) = (&cache, &worktree_rows) {
                cache::write(path, &rows, worktree_rows);
            }
            Message::Refreshed {
                rows,
                worktree_rows,
                titles,
            }
        });
    }

    fn start(&mut self, label: &str, job: impl FnOnce() -> Message + Send + 'static) {
        self.busy = Some(label.to_owned());
        worker::spawn(&self.sender, job);
    }

    pub fn receive(&mut self) {
        let messages: Vec<Message> = self.receiver.try_iter().collect();
        messages.into_iter().for_each(|message| self.apply(message));
    }

    fn apply(&mut self, message: Message) {
        match message {
            Message::Refreshed {
                titles,
                rows,
                worktree_rows,
            } => {
                self.refreshing = false;
                self.loaded = true;
                self.titles = titles;
                self.refreshed(rows, worktree_rows);
                if self.refresh_queued {
                    self.refresh_queued = false;
                    self.refresh();
                }
            }
            Message::Extras {
                path,
                ticket,
                pr,
                threads,
            } => {
                if self.loading_extras.as_ref() == Some(&path) {
                    self.loading_extras = None;
                }
                self.extras = Some(Extras {
                    path,
                    checked: Instant::now(),
                    ticket,
                    pr,
                    threads,
                });
            }
            Message::Done(result) => self.report(result),
            Message::RemoveQuestion { worktree, question } => {
                self.busy = None;
                self.modal = Some(Modal::Confirm {
                    question,
                    action: Confirmed::Remove {
                        worktree,
                        force: false,
                    },
                });
            }
            Message::Removed {
                worktree,
                force,
                result,
            } => {
                let branch = worktree
                    .branch
                    .clone()
                    .unwrap_or_else(|| worktree.path.clone());
                match result {
                    Err(error) if !force => {
                        self.status = Some((error, true));
                        self.modal = Some(Modal::Confirm {
                            question: "Force remove? Uncommitted changes will be lost".to_owned(),
                            action: Confirmed::Remove {
                                worktree,
                                force: true,
                            },
                        });
                    }
                    result => self.status = Some(to_status(result)),
                }
                self.removing.remove(&branch);
                self.refresh();
            }
            Message::Created { ticket, result } => {
                let created = result.is_ok();
                self.report(result);
                self.refresh();
                if let Some(ticket) =
                    ticket.filter(|ticket| created && ticket.source == Origin::Notion)
                    && let Some(notion) = self.notion.clone().filter(|notion| !notion.is_off())
                {
                    self.start("Reading the ticket workflow", move || {
                        Message::Plan(
                            worktree::get_start_plan(Some(&notion), &ticket.url)
                                .map_err(|error| error.to_string()),
                        )
                    });
                }
            }
            Message::Plan(plan) => {
                self.busy = None;
                match plan {
                    Ok(Some(plan)) => {
                        self.modal = Some(Modal::Confirm {
                            question: plan.question(),
                            action: Confirmed::Write(plan),
                        })
                    }
                    Err(error) => self.status = Some((error, true)),
                    Ok(None) => {}
                }
            }
            Message::Assistant { events, errors } => {
                self.assistant = Some(events);
                if let Some(error) = errors.into_iter().last() {
                    self.status = Some((error, true));
                }
            }
            Message::Notice(text) => self.notice(text),
            Message::Closed(result) => {
                self.report(result);
                self.refresh();
            }
        }
    }

    fn refreshed(&mut self, rows: Vec<Row>, worktree_rows: Result<Vec<WorktreeRow>, String>) {
        let selected = self
            .get_selected_row()
            .and_then(Row::get_id)
            .map(str::to_owned);
        let branch = self.entry().map(|entry| entry.branch.clone());
        let previous = self.states.each_ref().map(ListState::selected);
        self.rows = rows;
        self.worktree_rows = worktree_rows;
        let ticket_index = selected
            .and_then(|id| {
                self.rows
                    .iter()
                    .position(|row| row.get_id() == Some(id.as_str()))
            })
            .or_else(|| self.nearest(Panel::Issues, previous[0]));
        let worktree_index = branch
            .and_then(|branch| {
                self.worktree_rows
                    .as_ref()
                    .ok()?
                    .iter()
                    .position(|row| row.get_entry().is_some_and(|found| found.branch == branch))
            })
            .or_else(|| self.nearest(Panel::Worktrees, previous[1]));
        self.states[0].select(ticket_index);
        self.states[1].select(worktree_index);
    }

    pub fn update_extras(&mut self) {
        let Some(worktree) = self.worktree().cloned() else {
            return;
        };
        let fresh = self.extras.as_ref().is_some_and(|extras| {
            extras.path == worktree.path
                && extras.checked.elapsed()
                    < Duration::from_secs(config::tuning().preview.pr_cache_seconds)
        });
        if fresh || self.loading_extras.as_ref() == Some(&worktree.path) {
            return;
        }
        self.loading_extras = Some(worktree.path.clone());
        worker::spawn(&self.sender, move || {
            let branch = worktree.branch.clone().unwrap_or_default();
            let pr = github::pr(&branch);
            Message::Extras {
                ticket: git::branch_config(&branch, git::TICKET),
                threads: pr
                    .as_ref()
                    .map(|pr| github::get_unresolved_threads(pr.number))
                    .unwrap_or_default(),
                pr,
                path: worktree.path,
            }
        });
    }

    fn extras(&self) -> Option<&Extras> {
        self.extras
            .as_ref()
            .filter(|extras| Some(&extras.path) == self.worktree().map(|worktree| &worktree.path))
    }

    pub fn buttons(&self) -> Vec<Button> {
        self.buttons_for(self.panel)
    }

    pub fn bar_zone(panel: Panel) -> usize {
        panel.index() * 2 + 1
    }

    pub fn zone(&self) -> Zone {
        self.ring()[self.focus.zone.min(3)]
    }

    fn ring(&self) -> [Zone; 4] {
        let bar = |panel: Panel| {
            Zone::Buttons(if self.panel == panel {
                self.buttons_for(panel).len()
            } else {
                0
            })
        };
        [
            Zone::List,
            bar(Panel::Issues),
            Zone::List,
            bar(Panel::Worktrees),
        ]
    }

    fn navigate(&mut self, code: KeyCode) {
        let ring = self.ring();
        match self.focus.key(&ring, code) {
            Nav::Moved => {
                self.panel = if self.focus.zone < 2 {
                    Panel::Issues
                } else {
                    Panel::Worktrees
                }
            }
            Nav::Step(delta) => self.step(delta),
            Nav::Open => self.activate(),
            Nav::Press(index) => {
                if let Some(button) = self.buttons().get(index) {
                    self.panel_key(button.key);
                }
            }
            Nav::Shortcut => self.panel_key(code),
        }
    }

    fn buttons_for(&self, panel: Panel) -> Vec<Button> {
        match panel {
            Panel::Issues => self
                .get_selected_row()
                .and_then(Row::get_id)
                .map(|_| {
                    vec![
                        Button::new(KeyCode::Enter, "Open in browser", Kind::Browser),
                        Button::new(KeyCode::Char('w'), "Start work", Kind::Start),
                    ]
                })
                .unwrap_or_default(),
            Panel::Worktrees => {
                let new = Button::new(KeyCode::Char('n'), "New worktree", Kind::New);
                let entry = self.entry().filter(|_| !self.is_removing());
                let standard = match entry {
                    Some(Entry {
                        worktree: Some(_), ..
                    }) => [
                        Some(Button::new(KeyCode::Enter, "Open tab", Kind::Tab)),
                        Some(ui::editor_button(&self.editor)),
                        self.extras()
                            .and_then(|extras| extras.ticket.as_ref())
                            .map(|_| Button::new(KeyCode::Char('t'), "Open ticket", Kind::Ticket)),
                        self.extras()
                            .and_then(|extras| extras.pr.as_ref())
                            .map(|_| Button::new(KeyCode::Char('p'), "Open PR", Kind::Pr)),
                        self.extras()
                            .filter(|extras| !extras.threads.is_empty())
                            .map(|_| Button::new(KeyCode::Char('r'), "Address review", Kind::Pr)),
                        self.entry()
                            .filter(|entry| entry.behind > 0)
                            .map(|_| Button::new(KeyCode::Char('b'), "Rebase", Kind::Rebase)),
                        Some(new),
                        Some(Button::new(KeyCode::Char('d'), "Remove", Kind::Remove)),
                    ]
                    .into_iter()
                    .flatten()
                    .collect(),
                    Some(_) => vec![
                        Button::new(KeyCode::Char('c'), "Close tab", Kind::Remove),
                        new,
                    ],
                    None => vec![new],
                };
                standard
                    .into_iter()
                    .chain(('1'..='9').zip(&self.templates).map(|(key, template)| {
                        Button::new(KeyCode::Char(key), &template.label, Kind::Task)
                    }))
                    .collect()
            }
        }
    }

    fn open_extra(&mut self, code: KeyCode) {
        let Some(worktree) = self.worktree().cloned() else {
            return;
        };
        let result = match code {
            KeyCode::Char('e') => Some(
                ui::edit(&self.editor, &worktree.path)
                    .map(|()| format!("Opened {} in {}", worktree.path, self.editor)),
            ),
            KeyCode::Char('t') => self
                .extras()
                .and_then(|extras| extras.ticket.clone())
                .map(|ticket| ui::open(&ticket).map(|()| "Opened the ticket".to_owned())),
            KeyCode::Char('p') => self
                .extras()
                .and_then(|extras| extras.pr.clone())
                .map(|pr| ui::open(&pr.url).map(|()| format!("Opened PR #{}", pr.number))),
            _ => None,
        };
        if let Some(result) = result {
            self.report(text(result));
        }
    }

    fn get_selected_row(&self) -> Option<&Row> {
        self.rows.get(self.states[0].selected()?)
    }

    pub fn ticket(&self) -> Option<&Issue> {
        match self.get_selected_row()? {
            Row::Issue(issue, _) => Some(issue),
            _ => None,
        }
    }

    fn get_review_request(&self) -> Option<&ReviewRequest> {
        match self.get_selected_row()? {
            Row::Review(request) => Some(request),
            _ => None,
        }
    }

    pub fn entry(&self) -> Option<&Entry> {
        self.worktree_rows
            .as_ref()
            .ok()?
            .get(self.states[1].selected()?)?
            .get_entry()
    }

    fn is_removing(&self) -> bool {
        self.entry()
            .is_some_and(|entry| self.removing.contains(&entry.branch))
    }

    pub fn worktree(&self) -> Option<&Worktree> {
        self.entry()
            .filter(|_| !self.is_removing())?
            .worktree
            .as_ref()
    }

    fn selectable(&self, panel: Panel) -> Vec<usize> {
        match panel {
            Panel::Issues => self
                .rows
                .iter()
                .enumerate()
                .filter(|(_, row)| row.get_id().is_some())
                .map(|(index, _)| index)
                .collect(),
            Panel::Worktrees => self
                .worktree_rows
                .as_ref()
                .map(|rows| {
                    rows.iter()
                        .enumerate()
                        .filter(|(_, row)| row.get_entry().is_some())
                        .map(|(index, _)| index)
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    fn nearest(&self, panel: Panel, previous: Option<usize>) -> Option<usize> {
        ui::nearest(&self.selectable(panel), previous)
    }

    fn step(&mut self, delta: isize) {
        let items = self.selectable(self.panel);
        ui::step(&mut self.states[self.panel.index()], &items, delta);
    }

    pub fn notice(&mut self, text: String) {
        self.modal = Some(Modal::Notice { text, scroll: 0 });
    }

    fn dismiss_notice(&mut self) {
        if let Err(error) = whats_new::seen() {
            self.status = Some((error.to_string(), true));
        }
    }

    fn report(&mut self, result: Result<String, String>) {
        self.busy = None;
        self.status = Some(to_status(result));
    }

    fn activate(&mut self) {
        match self.panel {
            Panel::Issues => {
                if let Some(ticket) = self.ticket().cloned() {
                    self.start("Opening the ticket", move || {
                        Message::Done(text(actions::open_ticket(&ticket)))
                    });
                } else if let Some(request) = self.get_review_request().cloned() {
                    self.start("Opening the pull request", move || {
                        Message::Done(text(actions::open_review_request(&request)))
                    });
                }
            }
            Panel::Worktrees => {
                if let Some(worktree) = self.worktree().cloned() {
                    self.start("Opening the tab", move || {
                        Message::Done(text(actions::open_worktree(&worktree)))
                    });
                }
            }
        }
    }

    fn close_tab(&mut self) {
        let Some(entry) = self
            .entry()
            .filter(|entry| entry.worktree.is_none() && !self.is_removing())
        else {
            return;
        };
        let branch = entry.branch.clone();
        let Some(window) = entry.tab.clone() else {
            return;
        };
        self.start("Closing the tab", move || {
            Message::Closed(text(actions::close_tab(&window, &branch)))
        });
    }

    fn address_review(&mut self) {
        let Some(worktree) = self.worktree().cloned() else {
            return;
        };
        let Some(threads) = self
            .extras()
            .filter(|extras| !extras.threads.is_empty())
            .map(|extras| extras.threads.clone())
        else {
            return;
        };
        self.start("Sending the review comments", move || {
            Message::Done(text(actions::address_review(&worktree, &threads)))
        });
    }

    pub(super) fn rebase(&mut self) {
        let Some(entry) = self
            .entry()
            .filter(|entry| entry.worktree.is_some() && entry.behind > 0 && !self.is_removing())
        else {
            return;
        };
        let window = entry.tab.clone();
        self.start("Asking the agent to rebase", move || {
            Message::Done(text(actions::rebase(window.as_deref())))
        });
    }

    fn ask_remove(&mut self) {
        if let Some(worktree) = self.worktree().cloned() {
            self.start("Checking the worktree", move || Message::RemoveQuestion {
                question: actions::remove_question(&worktree),
                worktree,
            });
        }
    }

    fn confirmed(&mut self, action: Confirmed) {
        match action {
            Confirmed::Remove { worktree, force } => {
                let branch = worktree
                    .branch
                    .clone()
                    .unwrap_or_else(|| worktree.path.clone());
                self.removing.insert(branch);
                worker::spawn(&self.sender, move || Message::Removed {
                    result: text(actions::remove(&worktree, force)),
                    worktree,
                    force,
                });
            }
            Confirmed::Write(plan) => {
                let notion = self.notion.clone();
                self.start("Writing to Notion", move || {
                    Message::Done(
                        notion
                            .ok_or_else(|| "No Notion settings".to_owned())
                            .and_then(|notion| text(ticket::apply(&notion, &plan))),
                    )
                });
            }
        }
    }

    fn create(&mut self, branch: &str, ticket: Option<Issue>) {
        let branch = branch.trim().to_owned();
        if branch.is_empty() {
            return;
        }
        let zed_tasks = self.zed_tasks.clone();
        self.start("Creating the worktree", move || Message::Created {
            result: text(actions::new_worktree(
                &branch,
                zed_tasks.as_deref(),
                ticket.as_ref(),
            )),
            ticket,
        });
    }

    fn start_review(&mut self, request: ReviewRequest) {
        let zed_tasks = self.zed_tasks.clone();
        self.start("Creating the worktree", move || Message::Created {
            result: text(actions::start_review(&request, zed_tasks.as_deref())),
            ticket: None,
        });
    }

    pub(super) fn start_template(&mut self, digit: char) {
        let Some(template) = ('1'..='9')
            .zip(&self.templates)
            .find(|(key, _)| *key == digit)
            .map(|(_, template)| template.clone())
        else {
            return;
        };
        let zed_tasks = self.zed_tasks.clone();
        self.start("Creating the worktree", move || Message::Created {
            result: text(actions::start_template(&template, zed_tasks.as_deref())),
            ticket: None,
        });
    }
}
