use crate::git::{self, Worktree};
use crate::github::ReviewRequest;
use crate::issue::Issue;
use crate::process::run;
use crate::{Result, config, prompts, rex, worktree};
use std::path::Path;

pub fn name(worktree: &Worktree) -> String {
    worktree.branch.clone().unwrap_or_else(|| {
        Path::new(&worktree.path)
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    })
}

pub fn open_worktree(worktree: &Worktree) -> Result<String> {
    let branch = name(worktree);
    let label = worktree::tab_label(&branch, worktree::is_prepared(&branch));
    match worktree::tab(&branch)? {
        Some(window) => rex::focus(&window).map(|()| format!("Focused {label}")),
        None => worktree::open(&branch, &worktree.path, None).map(|_| format!("Opened {label}")),
    }
}

fn to_report(created: worktree::Created) -> String {
    created.warning.map_or_else(
        || format!("Created {}", created.path),
        |warning| format!("Created {} ({warning})", created.path),
    )
}

pub fn new_worktree(
    branch: &str,
    zed_tasks: Option<&Path>,
    ticket: Option<&Issue>,
) -> Result<String> {
    let task = ticket.map(|ticket| prompts::build_issue_task(&ticket.title));
    worktree::create(&worktree::Request {
        branch,
        zed_tasks,
        task: task.as_deref(),
        ticket: ticket.map(|ticket| ticket.url.as_str()),
        prepare: false,
        existing: false,
    })
    .map(to_report)
}

pub fn start_review(request: &ReviewRequest, zed_tasks: Option<&Path>) -> Result<String> {
    let task = prompts::build_review_task(request.number, &request.title, &request.url);
    worktree::create(&worktree::Request {
        branch: &request.head_ref_name,
        zed_tasks,
        task: Some(task.as_str()),
        ticket: None,
        prepare: false,
        existing: true,
    })
    .map(to_report)
}

pub fn start_template(template: &config::Template, zed_tasks: Option<&Path>) -> Result<String> {
    worktree::create(&worktree::Request {
        branch: &slug(&template.label),
        zed_tasks,
        task: Some(&template.task),
        ticket: None,
        prepare: false,
        existing: false,
    })
    .map(to_report)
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
        name(worktree)
    )
}

pub fn remove(worktree: &Worktree, force: bool) -> Result<String> {
    if let Some(window) = worktree::tab(&name(worktree))? {
        rex::close_window(&window)?;
    }
    git::remove_worktree(&worktree.path, force)?;
    Ok(format!("Removed {}", worktree.path))
}

pub fn close_tab(window: &str, branch: &str) -> Result<String> {
    rex::close_window(window)?;
    Ok(format!("Closed the tab of {branch}"))
}

pub fn open_ticket(ticket: &Issue) -> Result<String> {
    run("open", &[&ticket.url])?;
    Ok(format!("Opened {}", ticket.title))
}

pub fn open_review_request(request: &ReviewRequest) -> Result<String> {
    run("open", &[&request.url])?;
    Ok(format!("Opened PR #{}", request.number))
}

pub fn slug(title: &str) -> String {
    let max = config::tuning().preview.slug_max_length;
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
        .take_while(|(length, _)| *length <= max + 1)
        .map(|(_, word)| word)
        .collect::<Vec<_>>()
        .join("-");
    if joined.is_empty() {
        words
            .first()
            .map(|word| word.chars().take(max).collect())
            .unwrap_or_default()
    } else {
        joined
    }
}
