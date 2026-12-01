use super::app::{Row, WorktreeRow};
use crate::git::Worktree;
use crate::github::{Pr, Thread};
use crate::notion::Ticket;
use crate::ticket::Plan;

pub use crate::ui::spawn;

pub enum Message {
    Refreshed {
        titles: Vec<String>,
        rows: Vec<Row>,
        worktree_rows: Result<Vec<WorktreeRow>, String>,
    },
    Extras {
        path: String,
        ticket: Option<String>,
        pr: Option<Pr>,
        threads: Vec<Thread>,
    },
    Done(Result<String, String>),
    RemoveQuestion {
        worktree: Worktree,
        question: String,
    },
    Removed {
        worktree: Worktree,
        force: bool,
        result: Result<String, String>,
    },
    Created {
        ticket: Option<Ticket>,
        result: Result<String, String>,
    },
    Plan(Result<Option<Plan>, String>),
    Assistant {
        events: Vec<String>,
        errors: Vec<String>,
    },
    Notice(String),
    Closed(Result<String, String>),
}
