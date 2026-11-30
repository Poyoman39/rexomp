use crate::{Result, git, todo, worktree};
use std::path::PathBuf;

pub struct Summary {
    pub root: PathBuf,
    pub status: git::Status,
    pub task: Option<String>,
    pub ticket: Option<String>,
    pub todo: Option<Vec<todo::Item>>,
    pub commits: Result<Vec<String>, String>,
    pub stat: String,
    pub prepared: bool,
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
    Ok(Summary {
        prepared: worktree::is_prepared(&status.branch),
        task: git::branch_config(&status.branch, "description"),
        ticket: git::branch_config(&status.branch, "rexomp-ticket"),
        todo: todo::latest(&root.canonicalize().unwrap_or_else(|_| root.clone())),
        root,
        status,
        commits,
        stat,
    })
}
