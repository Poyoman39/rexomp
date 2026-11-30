use crate::config::Tasks;
use crate::zed::{self, Task};
use crate::{Result, rex};
use std::env;
use std::path::Path;

pub fn list(config: &Tasks, main: &Path) -> (Vec<Task>, Option<String>) {
    let (imported, warning) = config
        .zed_tasks
        .as_ref()
        .map(|file| zed::tasks(&main.join(file)))
        .transpose()
        .map_or_else(
            |error| (Vec::new(), Some(format!("Tasks not imported: {error}"))),
            |tasks| (tasks.unwrap_or_default(), None),
        );
    (
        imported
            .into_iter()
            .filter(|task| !config.list.iter().any(|own| own.name() == task.name()))
            .chain(config.list.iter().cloned())
            .collect(),
        warning,
    )
}

pub fn run(task: &Task, main: &Path, worktree: &str) -> Result<String> {
    let here =
        env::var("REX_BLOCK").map_err(|_| "Tasks run inside Rex only (REX_BLOCK is not set)")?;
    let blocks = rex::blocks()?;
    let window = blocks
        .iter()
        .find(|block| block.block_id == here)
        .map(|block| block.window_id.clone())
        .ok_or("This pane is not in a Rex tab")?;
    let label = task.name();
    if !task.allow_concurrent_runs.unwrap_or(false)
        && let Some(running) = blocks
            .iter()
            .find(|block| block.window_id == window && block.label == label)
    {
        rex::focus(&running.block_id)?;
        return Ok(format!("{label} is already running"));
    }
    let focus = task
        .reveal
        .as_deref()
        .is_none_or(|reveal| reveal == "always");
    let line = format!("{} && {}", zed::exports(main, worktree), task.shell());
    let size = crate::config::tuning().work.task_pane_percent;
    match task.hide.as_deref() {
        Some("on_success") => rex::split(
            &here,
            "below",
            size,
            label,
            worktree,
            focus,
            &[
                "sh",
                "-c",
                &format!(
                    "{line} || {{ code=$?; echo; echo \"{label} exited with $code\"; read _; }}"
                ),
            ],
        )
        .map(drop)?,
        Some("always") => rex::split(
            &here,
            "below",
            size,
            label,
            worktree,
            focus,
            &["sh", "-c", &line],
        )
        .map(drop)?,
        _ => rex::send(
            &rex::split(&here, "below", size, label, worktree, focus, &[])?,
            &line,
        )?,
    }
    Ok(format!("Started {label}"))
}
