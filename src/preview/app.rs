use super::actions;
use super::worker::{self, Message};
use crate::button::{Button, Kind, Theme};
use crate::config::{self, Github, Notion};
use crate::git::{self, Worktree};
use crate::github::{self, Pr, ReviewRequest};
use crate::notion::{self, Ticket};
use crate::rex::{self, Window};
use crate::session::{self, State};
use crate::ui::{Focus, Nav, Zone};
use crate::{ticket, ui, whats_new, worktree};
use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::widgets::ListState;
use std::iter;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

const DOUBLE_CLICK: Duration = Duration::from_millis(400);
const NO_TICKETS: &str = "No open tickets";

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

pub enum Row {
    Heading(String),
    Error(String),
    Empty(&'static str),
    Ticket(Ticket, Option<Pr>),
    Review(ReviewRequest),
}

impl Row {
    fn get_id(&self) -> Option<&str> {
        match self {
            Row::Ticket(ticket, _) => Some(&ticket.id),
            Row::Review(request) => Some(&request.url),
            Row::Heading(_) | Row::Error(_) | Row::Empty(_) => None,
        }
    }
}

pub struct Entry {
    pub branch: String,
    pub worktree: Option<Worktree>,
    pub tab: Option<String>,
    pub state: Option<State>,
    pub diffstat: Option<String>,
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
        ticket: Option<Ticket>,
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
}

pub struct App {
    notion: Option<Notion>,
    github: Option<Github>,
    titles: Vec<String>,
    zed_tasks: Option<PathBuf>,
    editor: String,
    pub theme: Theme,
    pub hover: Option<Position>,
    pointer: bool,
    extras: Option<Extras>,
    loading_extras: Option<String>,
    refreshing: bool,
    pub busy: Option<String>,
    pub assistant: Option<Vec<String>>,
    pub panel: Panel,
    pub rows: Vec<Row>,
    pub entries: Result<Vec<Entry>, String>,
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

fn section(heading: String, items: crate::Result<Vec<Row>>, empty: &'static str) -> Vec<Row> {
    iter::once(Row::Heading(heading))
        .chain(items.map_or_else(
            |error| vec![Row::Error(error.to_string())],
            |items| {
                if items.is_empty() {
                    vec![Row::Empty(empty)]
                } else {
                    items
                }
            },
        ))
        .collect()
}

fn find_linked_pr(ticket: &Ticket, branches: &[(String, String)]) -> Option<Pr> {
    branches
        .iter()
        .find(|(url, _)| *url == ticket.url)
        .and_then(|(_, branch)| github::pr(branch))
}

fn notion_rows(notion: Option<&Notion>, titles: &[String]) -> Vec<Row> {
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
            let branches = git::get_ticket_branches();
            titles
                .iter()
                .zip(notion::tickets(notion))
                .flat_map(|(title, tickets)| {
                    section(
                        title.clone(),
                        tickets.map(|tickets| {
                            tickets
                                .into_iter()
                                .map(|ticket| {
                                    let linked = find_linked_pr(&ticket, &branches);
                                    Row::Ticket(ticket, linked)
                                })
                                .collect()
                        }),
                        NO_TICKETS,
                    )
                })
                .collect()
        },
    )
}

fn rows(notion: Option<&Notion>, github: Option<&Github>, titles: &[String]) -> Vec<Row> {
    let notion_hidden = github.is_some() && notion.is_none_or(Notion::is_off);
    let notion_section = if notion_hidden {
        Vec::new()
    } else {
        notion_rows(notion, titles)
    };
    let repo = github
        .map(|github| github.repo.clone())
        .or_else(git::get_github_repo);
    notion_section
        .into_iter()
        .chain(github.into_iter().flat_map(|github| {
            section(
                format!("GitHub · {}", github.repo),
                github::issues(&github.repo).map(|issues| {
                    issues
                        .into_iter()
                        .map(|(ticket, linked)| Row::Ticket(ticket, linked))
                        .collect()
                }),
                NO_TICKETS,
            )
        }))
        .chain(
            repo.and_then(|repo| github::get_review_requests(&repo).ok())
                .into_iter()
                .flat_map(|requests| {
                    section(
                        "Review requests".to_owned(),
                        Ok(requests.into_iter().map(Row::Review).collect()),
                        "No review requests",
                    )
                }),
        )
        .collect()
}

fn has_work_block(window: &Window, blocks: &[rex::Block]) -> bool {
    blocks
        .iter()
        .any(|block| block.label == "Work" && block.window_id == window.window_id)
}

fn read_entries() -> Result<Vec<Entry>, String> {
    let worktrees = git::worktrees().map_err(|error| error.to_string())?;
    let windows = rex::windows().unwrap_or_default();
    let blocks = rex::blocks().unwrap_or_default();
    let main = worktrees.first().and_then(|worktree| worktree.branch.clone());
    let opened: Vec<Entry> = worktrees
        .into_iter()
        .skip(1)
        .map(|worktree| {
            let branch = actions::name(&worktree);
            let tab = worktree::find_tab(&branch, &windows).map(|window| window.window_id.clone());
            let state = tab
                .as_ref()
                .and_then(|_| session::read_state(Path::new(&worktree.path)));
            let diffstat = main
                .as_deref()
                .and_then(|main| git::diffstat(&worktree.path, main));
            Entry {
                branch,
                worktree: Some(worktree),
                tab,
                state,
                diffstat,
            }
        })
        .collect();
    let removed: Vec<Entry> = windows
        .iter()
        .filter(|window| has_work_block(window, &blocks))
        .filter(|window| {
            !opened
                .iter()
                .any(|entry| entry.tab.as_ref() == Some(&window.window_id))
        })
        .map(|window| Entry {
            branch: worktree::to_branch(&window.label),
            worktree: None,
            tab: Some(window.window_id.clone()),
            state: None,
            diffstat: None,
        })
        .collect();
    Ok(opened.into_iter().chain(removed).collect())
}

fn text(result: crate::Result<String>) -> Result<String, String> {
    result.map_err(|error| error.to_string())
}

impl App {
    pub fn new(
        notion: Option<Notion>,
        github: Option<Github>,
        zed_tasks: Option<PathBuf>,
        editor: String,
        theme: Theme,
    ) -> App {
        let (sender, receiver) = mpsc::channel();
        App {
            titles: Vec::new(),
            notion,
            github,
            zed_tasks,
            editor,
            theme,
            hover: None,
            pointer: false,
            extras: None,
            loading_extras: None,
            refreshing: false,
            busy: None,
            assistant: None,
            panel: Panel::Worktrees,
            rows: Vec::new(),
            entries: Ok(Vec::new()),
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
        }
    }

    pub fn sender(&self) -> Sender<Message> {
        self.sender.clone()
    }

    pub fn pending(&self) -> bool {
        self.busy.is_some() || self.extras_loading()
    }

    pub fn extras_loading(&self) -> bool {
        self.loading_extras.is_some()
            && self.loading_extras.as_ref() == self.worktree().map(|worktree| &worktree.path)
    }

    pub fn refresh(&mut self) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        let notion = self.notion.clone();
        let github = self.github.clone();
        let titles = self.titles.clone();
        worker::spawn(&self.sender, move || {
            let titles = if titles.is_empty() {
                notion.as_ref().map(notion::titles).unwrap_or_default()
            } else {
                titles
            };
            Message::Refreshed {
                rows: rows(notion.as_ref(), github.as_ref(), &titles),
                entries: read_entries(),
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
                entries,
            } => {
                self.refreshing = false;
                self.titles = titles;
                self.refreshed(rows, entries);
            }
            Message::Extras { path, ticket, pr } => {
                if self.loading_extras.as_ref() == Some(&path) {
                    self.loading_extras = None;
                }
                self.extras = Some(Extras {
                    path,
                    checked: Instant::now(),
                    ticket,
                    pr,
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
                match result {
                    Err(error) if !force => {
                        self.busy = None;
                        self.status = Some((error, true));
                        self.modal = Some(Modal::Confirm {
                            question: "Force remove? Uncommitted changes will be lost".to_owned(),
                            action: Confirmed::Remove {
                                worktree,
                                force: true,
                            },
                        });
                    }
                    result => self.report(result),
                }
                self.refresh();
            }
            Message::Created { ticket, result } => {
                let created = result.is_ok();
                self.report(result);
                self.refresh();
                if let Some(ticket) =
                    ticket.filter(|ticket| created && ticket.url.contains("notion.so"))
                    && let Some(notion) = self.notion.clone().filter(|notion| !notion.is_off())
                {
                    self.start("Reading the ticket workflow", move || {
                        Message::Plan(
                            ticket::start_plan(&notion, &ticket.url)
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

    fn refreshed(&mut self, rows: Vec<Row>, entries: Result<Vec<Entry>, String>) {
        let selected = self
            .get_selected_row()
            .and_then(Row::get_id)
            .map(str::to_owned);
        let branch = self.entry().map(|entry| entry.branch.clone());
        let previous = self.states.each_ref().map(ListState::selected);
        self.rows = rows;
        self.entries = entries;
        let ticket_index = selected
            .and_then(|id| {
                self.rows
                    .iter()
                    .position(|row| row.get_id() == Some(id.as_str()))
            })
            .or_else(|| self.nearest(Panel::Issues, previous[0]));
        let worktree_index = branch
            .and_then(|branch| {
                self.entries
                    .as_ref()
                    .ok()?
                    .iter()
                    .position(|found| found.branch == branch)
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
            Message::Extras {
                ticket: git::branch_config(&branch, "rexomp-ticket"),
                pr: github::pr(&branch),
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
                match self.entry() {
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
                }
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

    pub fn ticket(&self) -> Option<&Ticket> {
        match self.get_selected_row()? {
            Row::Ticket(ticket, _) => Some(ticket),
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
        self.entries.as_ref().ok()?.get(self.states[1].selected()?)
    }

    pub fn worktree(&self) -> Option<&Worktree> {
        self.entry()?.worktree.as_ref()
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
            Panel::Worktrees => (0..self.entries.as_ref().map_or(0, Vec::len)).collect(),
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
        self.status = Some(result.map_or_else(|error| (error, true), |message| (message, false)));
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
        let Some(entry) = self.entry().filter(|entry| entry.worktree.is_none()) else {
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
                self.start("Removing the worktree", move || Message::Removed {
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

    fn create(&mut self, branch: &str, ticket: Option<Ticket>) {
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

    pub fn key(&mut self, key: KeyEvent) {
        if !key.is_press() {
            return;
        }
        match self.modal.take() {
            Some(modal) => self.modal_key(modal, key.code),
            None => self.navigate(key.code),
        }
    }

    fn modal_key(&mut self, modal: Modal, code: KeyCode) {
        match modal {
            Modal::Notice { text, scroll } => match code {
                KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q') => self.dismiss_notice(),
                KeyCode::Up | KeyCode::Char('k') => {
                    self.modal = Some(Modal::Notice {
                        text,
                        scroll: scroll.saturating_sub(1),
                    })
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.modal = Some(Modal::Notice {
                        text,
                        scroll: scroll.saturating_add(1),
                    })
                }
                _ => self.modal = Some(Modal::Notice { text, scroll }),
            },
            Modal::Confirm { question, action } => match code {
                KeyCode::Char('y' | 'Y') => self.confirmed(action),
                KeyCode::Char('n' | 'N') | KeyCode::Esc | KeyCode::Enter => {}
                _ => self.modal = Some(Modal::Confirm { question, action }),
            },
            Modal::Input {
                title,
                mut text,
                ticket,
            } => match code {
                KeyCode::Enter => self.create(&text, ticket),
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
            (KeyCode::Char('c'), Panel::Worktrees) => self.close_tab(),
            (KeyCode::Char('e' | 't' | 'p'), Panel::Worktrees) => self.open_extra(code),
            (KeyCode::Char('w'), Panel::Issues) => {
                if let Some(request) = self.get_review_request().cloned() {
                    self.start_review(request);
                } else {
                    self.modal = self.ticket().cloned().map(|ticket| Modal::Input {
                        title: "Branch for this ticket".to_owned(),
                        text: actions::slug(&ticket.title),
                        ticket: Some(ticket),
                    });
                }
            }
            _ => {}
        }
    }

    pub fn pointer(&mut self) {
        let over = self.hover.is_some_and(|at| match self.modal {
            None => self.areas.buttons.iter().any(|(area, _)| area.contains(at)),
            Some(Modal::Confirm { .. }) => {
                self.areas.yes.contains(at) || self.areas.no.contains(at)
            }
            Some(_) => false,
        });
        if over != self.pointer {
            self.pointer = over;
            crate::button::pointer(over);
        }
    }

    pub fn mouse(&mut self, mouse: MouseEvent) {
        if mouse.kind == MouseEventKind::Moved {
            self.hover = self.focused.then(|| Position::new(mouse.column, mouse.row));
            return;
        }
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
                Modal::Confirm { action, .. } if self.areas.yes.contains(at) => {
                    self.confirmed(action)
                }
                Modal::Confirm { .. } if self.areas.no.contains(at) => {}
                Modal::Notice { .. } => self.dismiss_notice(),
                modal => self.modal = Some(modal),
            }
            return;
        }
        if let Some(code) = self
            .areas
            .buttons
            .iter()
            .find(|(area, _)| area.contains(at))
            .map(|(_, code)| *code)
        {
            return self.panel_key(code);
        }
        let Some(panel) = [Panel::Issues, Panel::Worktrees]
            .into_iter()
            .find(|panel| self.areas.panels[panel.index()].contains(at))
        else {
            return;
        };
        self.panel = panel;
        self.focus.set(panel.index() * 2);
        let Some(row) = ui::clicked_row(
            &self.states[panel.index()],
            self.areas.lists[panel.index()],
            at.y,
        ) else {
            return;
        };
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
