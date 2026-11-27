use crate::{Result, run};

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
