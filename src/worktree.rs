use crate::{Result, git, rex};
use std::env;

pub fn new(branch: &str) -> Result<()> {
    let root = git::root()?;
    let path = root
        .with_file_name(format!(
            "{}-{}",
            git::project_name(&root),
            branch.replace('/', "-")
        ))
        .to_string_lossy()
        .into_owned();
    git::add_worktree(&path, branch)?;
    rex::new_window(
        branch,
        &path,
        &[
            "omp",
            "--append-system-prompt",
            &format!(
                "You work in the git worktree of branch `{branch}`. When your task is finished, run `{} report \"{branch}: <one-line summary>\"` so the Rexomp director is told.",
                env::current_exe()?.to_string_lossy()
            ),
        ],
    )?;
    println!("{path}");
    Ok(())
}
