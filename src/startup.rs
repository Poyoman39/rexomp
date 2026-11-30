use crate::{Result, first_start, git, plugin, rex};
use std::env;
use std::os::unix::process::CommandExt;
use std::process::Command;

const SUFFIX: &str = " - rexomp";

fn name_main_tab(window: &str, project: &str) -> Result<()> {
    let label = format!("★ {project}");
    if rex::windows()?
        .iter()
        .any(|found| found.window_id == window && found.label == label)
    {
        return Ok(());
    }
    rex::rename_window(window, &label)
}

pub fn run(config_found: bool) -> Result<()> {
    let block =
        env::var("REX_BLOCK").map_err(|_| "rexomp must run inside Rex (REX_BLOCK is not set)")?;
    if let Some(project) = rex::session_label()?.strip_suffix(SUFFIX) {
        let window = rex::director()?
            .ok_or("no Director pane in this Rex session")?
            .window_id;
        name_main_tab(&window, project)?;
        return rex::focus(&window);
    }
    let root = git::root()?;
    let project = git::project_name(&root);
    let exe = env::current_exe()?.to_string_lossy().into_owned();
    if !config_found && first_start::run()? {
        rex::new_window("Setup", &root.to_string_lossy(), &[&exe, "setup"])?;
    }
    rex::rename_session(&format!("{project}{SUFFIX}"))?;
    rex::rename_block(&block, "Director")?;
    if let Some(window) = rex::blocks()?
        .into_iter()
        .find(|found| found.block_id == block)
    {
        name_main_tab(&window.window_id, &project)?;
    }
    rex::split(
        &block,
        "right",
        crate::config::tuning().preview.width_percent,
        "Preview",
        &root.to_string_lossy(),
        false,
        &[&exe, "preview"],
    )?;
    let omp = plugin::omp(
        &format!(
            "You are the Rexomp director of this project. You never write, edit or fix code yourself, not even a one-line change. You manage worktrees and tasks only. To start any piece of work, use `/rexomp:new-worktree <task>`, or run `{exe} worktree new <branch> --task \"<task>\"`: it creates a git worktree on a new branch and opens a Rex tab with its own omp agent, where the work happens. Work tabs send you their reports by typing them into your pane: read them and keep the user informed.\n\nLines starting with `[assistant]` are typed into your pane by Rexomp's assistant. Handle them yourself, without asking the user:\n- A new Notion ticket, or a Slack message that reports a bug or asks for a fix: start a prepared worktree with `{exe} worktree new <branch> --prepare --task \"<the task in one or two sentences, with the link>\"`, adding `--ticket <url>` for a Notion ticket. Pick the branch name yourself: `<type>/<id>-<slug>`, 3 to 6 lowercase ASCII words, at most 50 characters. Then tell the user in one line what you started and why.\n- Any other Slack message (a question, chatter): summarize it to the user in one line, without a worktree.\n- When the line shows the prepared worktrees at their maximum, or the command refuses for that reason, list the item to the user as pending instead."
        ),
        None,
    )?;
    Err(Command::new(&omp[0]).args(&omp[1..]).exec().into())
}
