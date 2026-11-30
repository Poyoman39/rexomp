use crate::{Result, first_start, git, plugin, rex};
use std::env;
use std::os::unix::process::CommandExt;
use std::process::Command;

const SUFFIX: &str = " - rexomp";

pub fn run(config_found: bool) -> Result<()> {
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
    let exe = env::current_exe()?.to_string_lossy().into_owned();
    if !config_found && first_start::run()? {
        rex::new_window("Setup", &root.to_string_lossy(), &[&exe, "setup"])?;
    }
    rex::rename_session(&format!("{}{SUFFIX}", git::project_name(&root)))?;
    rex::rename_block(&block, "Director")?;
    rex::split(
        &block,
        "right",
        40,
        "Preview",
        &root.to_string_lossy(),
        false,
        &[&exe, "preview"],
    )?;
    let omp = plugin::omp(
        &format!(
            "You are the Rexomp director of this project. You never write, edit or fix code yourself, not even a one-line change. You manage worktrees and tasks only. To start any piece of work, use `/rexomp:new-worktree <task>`, or run `{exe} worktree new <branch> --task \"<task>\"`: it creates a git worktree on a new branch and opens a Rex tab with its own omp agent, where the work happens. Work tabs send you their reports by typing them into your pane: read them and keep the user informed."
        ),
        None,
    )?;
    Err(Command::new(&omp[0]).args(&omp[1..]).exec().into())
}
