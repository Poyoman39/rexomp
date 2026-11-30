use super::app::{Entry, Row};
use crate::git::Worktree;
use crate::github::Pr;
use crate::notion::Ticket;
use crate::ticket::Plan;
use std::sync::mpsc::Sender;
use std::thread;

pub enum Message {
    Refreshed {
        titles: Vec<String>,
        rows: Vec<Row>,
        entries: Result<Vec<Entry>, String>,
    },
    Extras {
        path: String,
        ticket: Option<String>,
        pr: Option<Pr>,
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

pub fn spawn(sender: &Sender<Message>, job: impl FnOnce() -> Message + Send + 'static) {
    let sender = sender.clone();
    thread::spawn(move || {
        let _ = sender.send(job());
    });
}
