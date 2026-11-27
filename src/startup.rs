use crate::{Result, git, rex};
use std::env;
use std::os::unix::process::CommandExt;
use std::process::Command;

const SUFFIX: &str = " - rexomp";

const DIRECTOR_PROMPT: &str = "You are the Rexomp director of this project. You never write, edit or fix code yourself, not even a one-line change. You manage worktrees and tasks only. To start any piece of work, run `rexomp worktree new <branch>`: it creates a git worktree on a new branch and opens a Rex tab with its own omp agent, where the work happens. Work tabs send you their reports by typing them into your pane: read them and keep the user informed.";

pub fn run() -> Result<()> {
    let block =
        env::var("REX_BLOCK").map_err(|_| "rexomp must run inside Rex (REX_BLOCK is not set)")?;
    if rex::session_label()?.ends_with(SUFFIX) {
        return rex::focus(
            &rex::director()?
                .ok_or("no Director pane in this Rex session")?
                .window_id,
        );
    }
    let root = git::root()?;
    rex::rename_session(&format!("{}{SUFFIX}", git::project_name(&root)))?;
    rex::rename_block(&block, "Director")?;
    rex::split_right(
        &block,
        "Preview",
        &root.to_string_lossy(),
        &[&env::current_exe()?.to_string_lossy(), "preview"],
    )?;
    Err(Command::new("omp")
        .args(["--append-system-prompt", DIRECTOR_PROMPT])
        .exec()
        .into())
}
