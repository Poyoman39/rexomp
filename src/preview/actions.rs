use crate::git::{self, Worktree};
use crate::notion::Ticket;
use crate::{Result, rex, run, worktree};
use std::path::Path;

fn name(worktree: &Worktree) -> String {
    worktree.branch.clone().unwrap_or_else(|| {
        Path::new(&worktree.path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    })
}

pub fn label(worktree: &Worktree) -> String {
    worktree::tab_label(&name(worktree))
}

pub fn open_worktree(worktree: &Worktree) -> Result<String> {
    let label = label(worktree);
    match rex::window(&label)? {
        Some(window) => rex::focus(&window).map(|()| format!("Focused {label}")),
        None => {
            worktree::open(&name(worktree), &worktree.path, None).map(|_| format!("Opened {label}"))
        }
    }
}

pub fn new_worktree(
    branch: &str,
    zed_tasks: Option<&Path>,
    ticket: Option<&Ticket>,
) -> Result<String> {
    let task = ticket.map(|ticket| format!("Work on this Notion ticket: {}", ticket.title));
    let created = worktree::create(&worktree::Request {
        branch,
        zed_tasks,
        task: task.as_deref(),
        ticket: ticket.map(|ticket| ticket.url.as_str()),
        prepare: false,
    })?;
    Ok(created.warning.map_or_else(
        || format!("Created {}", created.path),
        |warning| format!("Created {} ({warning})", created.path),
    ))
}

pub fn remove_question(worktree: &Worktree) -> String {
    let uncommitted = git::uncommitted(&worktree.path).map_or_else(
        |error| error.to_string(),
        |count| format!("{count} uncommitted files"),
    );
    let unpushed = git::unpushed(&worktree.path).map_or_else(
        || "no upstream".to_owned(),
        |count| format!("{count} unpushed commits"),
    );
    format!(
        "Remove worktree {}? {uncommitted}, {unpushed}.",
        label(worktree)
    )
}

pub fn remove(worktree: &Worktree, force: bool) -> Result<String> {
    if let Some(window) = rex::window(&label(worktree))? {
        rex::close_window(&window)?;
    }
    git::remove_worktree(&worktree.path, force)?;
    Ok(format!("Removed {}", worktree.path))
}

pub fn open_ticket(ticket: &Ticket) -> Result<String> {
    run("open", &[&ticket.url])?;
    Ok(format!("Opened {}", ticket.title))
}

pub fn slug(title: &str) -> String {
    let lower = title.to_lowercase();
    let words: Vec<&str> = lower
        .split(|character: char| !character.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let joined = words
        .iter()
        .scan(0, |length, word| {
            *length += word.len() + 1;
            Some((*length, *word))
        })
        .take_while(|(length, _)| *length <= 41)
        .map(|(_, word)| word)
        .collect::<Vec<_>>()
        .join("-");
    if joined.is_empty() {
        words
            .first()
            .map(|word| word.chars().take(40).collect())
            .unwrap_or_default()
    } else {
        joined
    }
}
