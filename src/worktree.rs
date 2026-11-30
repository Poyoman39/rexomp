use crate::{Result, git, rex, zed};
use std::env;
use std::path::Path;

fn single(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn double(text: &str) -> String {
    format!(
        "\"{}\"",
        text.replace('\\', r"\\")
            .replace('"', "\\\"")
            .replace('`', "\\`")
    )
}

fn script(main: &Path, worktree: &str, tasks: &[zed::Task]) -> String {
    let steps = tasks
        .iter()
        .map(|task| {
            let exports = task
                .env
                .iter()
                .map(|(name, value)| format!("export {name}={} && ", double(value)))
                .collect::<String>();
            let args = task
                .args
                .iter()
                .map(|arg| format!(" {}", double(arg)))
                .collect::<String>();
            format!(
                "echo {} && (cd {} && {exports}{}{args})",
                single(&format!(
                    "> {}",
                    task.label.as_deref().unwrap_or(&task.command)
                )),
                double(task.cwd.as_deref().unwrap_or("$ZED_WORKTREE_ROOT")),
                task.command
            )
        })
        .collect::<Vec<_>>()
        .join(" && ");
    let keep = if tasks
        .iter()
        .any(|task| task.hide.as_deref() == Some("never"))
    {
        "; echo; echo 'Worktree init done.'; read _"
    } else {
        ""
    };
    format!(
        "export ZED_MAIN_GIT_WORKTREE={} ZED_WORKTREE_ROOT={} && {{ {steps}; }} || {{ echo; echo 'rexomp: worktree init failed'; read _; exit 1; }}{keep}",
        single(&main.to_string_lossy()),
        single(worktree)
    )
}

pub fn new(branch: &str, zed_tasks: Option<&Path>) -> Result<()> {
    let root = git::root()?;
    let path = root
        .with_file_name(format!(
            "{}-{}",
            git::project_name(&root),
            branch.replace('/', "-")
        ))
        .to_string_lossy()
        .into_owned();
    let tasks = zed_tasks
        .map(|file| zed::init_tasks(&root.join(file)))
        .transpose()
        .unwrap_or_else(|error| {
            eprintln!("rexomp: worktree init skipped: {error}");
            None
        })
        .unwrap_or_default();
    git::add_worktree(&path, branch)?;
    let block = rex::new_window(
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
    if !tasks.is_empty() {
        rex::split_right(
            &block,
            "Init",
            &path,
            &["sh", "-c", &script(&root, &path, &tasks)],
        )?;
    }
    println!("{path}");
    Ok(())
}
