use crate::{Result, git, plugin, rex, zed};
use std::env;
use std::fs;
use std::path::Path;

const TAB: &str = "rexomp-tab";

fn script(main: &Path, worktree: &str, tasks: &[zed::Task]) -> String {
    let steps = tasks
        .iter()
        .map(|task| {
            format!(
                "{} && {}",
                zed::echo(&format!("> {}", task.name())),
                task.shell()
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
        "{} && {{ {steps}; }} || {{ echo; echo 'rexomp: worktree init failed'; read _; exit 1; }}{keep}",
        zed::exports(main, worktree)
    )
}

pub struct Created {
    pub path: String,
    pub warning: Option<String>,
}

pub struct Request<'a> {
    pub branch: &'a str,
    pub zed_tasks: Option<&'a Path>,
    pub task: Option<&'a str>,
    pub ticket: Option<&'a str>,
    pub prepare: bool,
    pub existing: bool,
}

pub fn is_prepared(branch: &str) -> bool {
    git::branch_config(branch, "rexomp-prepared").as_deref() == Some("true")
}

pub fn prepared_count() -> Result<usize> {
    Ok(git::worktrees()?
        .iter()
        .filter_map(|worktree| worktree.branch.as_deref())
        .filter(|branch| is_prepared(branch))
        .count())
}

pub fn tab_label(branch: &str) -> String {
    let short = match branch.split_once('/') {
        Some((kind @ ("feat" | "fix" | "perf" | "refactor" | "chore"), name)) => {
            format!("[{kind}] {name}")
        }
        _ => format!("· {branch}"),
    };
    if is_prepared(branch) {
        format!("⚗ {short}")
    } else {
        short
    }
}

pub fn to_branch(label: &str) -> String {
    let short = label.strip_prefix("⚗ ").unwrap_or(label);
    short.strip_prefix("· ").map_or_else(
        || {
            short
                .strip_prefix('[')
                .and_then(|rest| rest.split_once("] "))
                .map_or_else(|| short.to_owned(), |(kind, name)| format!("{kind}/{name}"))
        },
        str::to_owned,
    )
}

pub fn find_tab<'a>(branch: &str, windows: &'a [rex::Window]) -> Option<&'a rex::Window> {
    let stored = git::branch_config(branch, TAB);
    let label = tab_label(branch);
    windows
        .iter()
        .find(|window| Some(&window.window_id) == stored.as_ref())
        .or_else(|| windows.iter().find(|window| window.label == label))
}

pub fn tab(branch: &str) -> Result<Option<String>> {
    Ok(find_tab(branch, &rex::windows()?).map(|window| window.window_id.clone()))
}

pub fn stale_tabs() -> Result<Vec<String>> {
    let windows: Vec<String> = rex::windows()?
        .into_iter()
        .map(|window| window.window_id)
        .collect();
    let pattern = format!("^branch\\..*\\.{TAB}$");
    Ok(crate::run("git", &["config", "--get-regexp", &pattern])
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (key, window) = line.split_once(' ')?;
            let branch = key
                .strip_prefix("branch.")?
                .strip_suffix(&format!(".{TAB}"))?;
            (!windows.iter().any(|found| found == window)).then(|| branch.to_owned())
        })
        .collect())
}

pub fn forget_tab(branch: &str) -> Result<()> {
    crate::run(
        "git",
        &["config", "--unset", &format!("branch.{branch}.{TAB}")],
    )
    .map(drop)
}

pub fn open(branch: &str, path: &str, prompt: Option<&str>) -> Result<String> {
    let exe = env::current_exe()?.to_string_lossy().into_owned();
    let check = crate::config::tuning().run.as_ref().map_or_else(String::new, |_| {
        format!(
            " To check a visible change, run `{exe} project start`, open the url from `{exe} project open` in your browser tab and take screenshots to attach to your final report."
        )
    });
    let report = format!(
        "You work in the git worktree of branch `{branch}`. When your task is finished, run `{exe} report`, then send `\"{branch}: <one-line summary>\"` to the `agent://<pid>` address it prints, with `write agent://<pid>`, so the Rexomp director is told.{check}"
    );
    let system = if is_prepared(branch) {
        format!(
            "{report}\n\nThis is a prepared worktree, started by the Rexomp assistant before the user looked at the task. Investigate, write the fix and run the project's checks. Never commit, push, open a pull request, write to Notion or reply on Slack: the user reviews first. When the fix is ready, run `{exe} report`, then send `\"{branch}: fix ready for review — <summary>\"` to the `agent://<pid>` address it prints, with `write agent://<pid>`."
        )
    } else {
        crate::config::tuning()
            .prompts
            .get("worktree")
            .map(|prompt| format!("{report}\n\n{prompt}"))
            .unwrap_or(report)
    };
    let omp = rex::new_window(
        &tab_label(branch),
        path,
        &plugin::omp(&system, prompt)?
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    )?;
    if let Some(block) = rex::blocks()?
        .into_iter()
        .find(|block| block.block_id == omp)
    {
        git::set_branch_config(branch, TAB, &block.window_id)?;
    }
    rex::split(
        &omp,
        "right",
        crate::config::tuning().work.width_percent,
        "Work",
        path,
        false,
        &[&exe, "status"],
    )
}

pub fn create(request: &Request) -> Result<Created> {
    let branch = request.branch;
    let root = git::root()?;
    let path = zed::worktree_path(&root, &git::project_name(&root), branch);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let path = path.to_string_lossy().into_owned();
    let (tasks, warning) = request
        .zed_tasks
        .map(|file| zed::init_tasks(&root.join(file)))
        .transpose()
        .map_or_else(
            |error| (Vec::new(), Some(format!("worktree init skipped: {error}"))),
            |tasks| (tasks.unwrap_or_default(), None),
        );
    if request.existing {
        git::add_existing_worktree(&path, branch)?;
    } else {
        git::add_worktree(&path, branch)?;
    }
    [
        ("description", request.task),
        ("rexomp-ticket", request.ticket),
        ("rexomp-prepared", request.prepare.then_some("true")),
    ]
    .into_iter()
    .filter_map(|(key, value)| Some((key, value?)))
    .try_for_each(|(key, value)| git::set_branch_config(branch, key, value))?;
    let prompt = match (request.task, request.ticket) {
        (Some(task), Some(ticket)) => Some(format!("{task}\n{ticket}")),
        (Some(task), None) => Some(task.to_owned()),
        (None, Some(ticket)) => Some(format!("Work on this ticket: {ticket}")),
        (None, None) => None,
    };
    let work = open(branch, &path, prompt.as_deref())?;
    if !tasks.is_empty() {
        rex::split(
            &work,
            "below",
            crate::config::tuning().worktree.init_pane_percent,
            "Init",
            &path,
            false,
            &["sh", "-c", &script(&root, &path, &tasks)],
        )?;
    }
    Ok(Created { path, warning })
}

pub fn new(request: &Request) -> Result<()> {
    let created = create(request)?;
    if let Some(warning) = created.warning {
        eprintln!("rexomp: {warning}");
    }
    println!("{}", created.path);
    Ok(())
}
