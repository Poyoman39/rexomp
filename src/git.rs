use crate::{Result, run};
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Worktree {
    pub path: String,
    pub branch: Option<String>,
}

pub fn worktrees() -> Result<Vec<Worktree>> {
    Ok(run("git", &["worktree", "list", "--porcelain"])?
        .split("\n\n")
        .filter_map(|entry| {
            Some(Worktree {
                path: entry
                    .lines()
                    .find_map(|line| line.strip_prefix("worktree "))?
                    .to_owned(),
                branch: entry
                    .lines()
                    .find_map(|line| line.strip_prefix("branch refs/heads/"))
                    .map(str::to_owned),
            })
        })
        .collect())
}

pub fn root() -> Result<PathBuf> {
    Ok(PathBuf::from(
        worktrees()?
            .into_iter()
            .next()
            .ok_or("no git worktree found")?
            .path,
    ))
}

pub fn project_name(root: &Path) -> String {
    root.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub fn add_worktree(path: &str, branch: &str) -> Result<()> {
    run("git", &["worktree", "add", "-b", branch, path]).map(drop)
}

pub fn uncommitted(path: &str) -> Result<usize> {
    Ok(run("git", &["-C", path, "status", "--porcelain"])?
        .lines()
        .count())
}

pub fn unpushed(path: &str) -> Option<usize> {
    run("git", &["-C", path, "log", "--oneline", "@{u}.."])
        .ok()
        .map(|log| log.lines().count())
}

pub fn remove_worktree(path: &str, force: bool) -> Result<()> {
    let flags: &[&str] = if force { &["--force"] } else { &[] };
    run("git", &[&["worktree", "remove"], flags, &[path]].concat()).map(drop)
}
