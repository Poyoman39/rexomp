use crate::{Result, git, session, worktree};
use std::path::PathBuf;

pub struct Summary {
    pub root: PathBuf,
    pub status: git::Status,
    pub task: Option<String>,
    pub ticket: Option<String>,
    pub todo: Option<Vec<session::Item>>,
    pub screenshots: Vec<PathBuf>,
    pub usage: Option<String>,
    pub commits: Result<Vec<String>, String>,
    pub stat: String,
    pub prepared: bool,
    pub main: Option<String>,
    pub behind: usize,
}

pub fn load() -> Result<Summary> {
    let root = git::toplevel()?;
    let status = git::status()?;
    let (commits, stat) = git::base().map_or_else(
        || (Err("No base branch found".to_owned()), String::new()),
        |base| {
            (
                git::commits_since(&base).map_err(|error| error.to_string()),
                git::shortstat_since(&base).unwrap_or_default(),
            )
        },
    );
    let session_root = root.canonicalize().unwrap_or_else(|_| root.clone());
    let main = git::worktrees()
        .ok()
        .and_then(|worktrees| worktrees.into_iter().next())
        .and_then(|worktree| worktree.branch);
    let behind = main
        .as_deref()
        .and_then(|main| git::behind(&root.to_string_lossy(), main))
        .unwrap_or(0);
    Ok(Summary {
        prepared: worktree::is_prepared(&status.branch),
        task: git::branch_config(&status.branch, git::DESCRIPTION),
        ticket: git::branch_config(&status.branch, git::TICKET),
        todo: session::read_todo(&session_root),
        screenshots: session::read_screenshots(&session_root),
        usage: session::read_usage(&session_root).map(|usage| session::to_usage_text(&usage)),
        root,
        status,
        commits,
        stat,
        main,
        behind,
    })
}
