use crate::config::Notion;
use crate::{Result, git, plugin, prompt, prompts, rex, ticket, zed};
use std::env;
use std::fs;
use std::path::Path;

const AGENT: &str = "Agent";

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
    git::branch_config(branch, git::PREPARED).as_deref() == Some("true")
}

pub fn prepared_count() -> Result<usize> {
    Ok(git::worktrees()?
        .iter()
        .filter_map(|worktree| worktree.branch.as_deref())
        .filter(|branch| is_prepared(branch))
        .count())
}

pub fn tab_label(branch: &str, prepared: bool) -> String {
    let short = match branch.split_once('/') {
        Some((kind @ ("feat" | "fix" | "perf" | "refactor" | "chore"), name)) => {
            format!("[{kind}] {name}")
        }
        _ => format!("· {branch}"),
    };
    if prepared {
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

pub fn find_tab<'a>(
    branch: &str,
    stored: Option<&str>,
    prepared: bool,
    windows: &'a [rex::Window],
) -> Option<&'a rex::Window> {
    let label = tab_label(branch, prepared);
    windows
        .iter()
        .find(|window| Some(window.window_id.as_str()) == stored)
        .or_else(|| windows.iter().find(|window| window.label == label))
}

pub fn tab(branch: &str) -> Result<Option<String>> {
    Ok(find_tab(
        branch,
        git::branch_config(branch, git::TAB).as_deref(),
        is_prepared(branch),
        &rex::windows()?,
    )
    .map(|window| window.window_id.clone()))
}

pub fn stale_tabs() -> Result<Vec<String>> {
    let windows: Vec<String> = rex::windows()?
        .into_iter()
        .map(|window| window.window_id)
        .collect();
    Ok(git::get_branch_configs(git::TAB)
        .into_iter()
        .filter(|(_, window)| !windows.iter().any(|found| found == window))
        .map(|(branch, _)| branch)
        .collect())
}

pub fn forget_tab(branch: &str) -> Result<()> {
    git::unset_branch_config(branch, git::TAB)
}

pub fn get_keep_reason(path: &str, main: Option<&str>) -> Option<String> {
    match (git::uncommitted(path), git::unpushed(path)) {
        (Err(error), _) => Some(format!("its status cannot be read ({error})")),
        (Ok(count), _) if count > 0 => Some(format!("it has {count} uncommitted files")),
        (_, None) if main.and_then(|main| git::ahead(path, main)) == Some(0) => None,
        (_, None) => Some("it has no upstream".to_owned()),
        (_, Some(count)) if count > 0 => Some(format!("it has {count} unpushed commits")),
        _ => None,
    }
}

pub fn ask_agent(blocks: &[rex::Block], window: Option<&str>, text: &str) -> Result<()> {
    let agent = window
        .and_then(|window| {
            blocks
                .iter()
                .find(|block| block.window_id == window && block.label == AGENT)
        })
        .ok_or("No agent pane in this tab")?;
    rex::send(&agent.block_id, text)
}

pub fn ask_rebase(blocks: &[rex::Block], window: Option<&str>, main: &str) -> Result<String> {
    ask_agent(blocks, window, &prompts::build_rebase_prompt(main))?;
    Ok(format!("Asked the agent to rebase on {main}"))
}

pub fn open(branch: &str, path: &str, prompt: Option<&str>) -> Result<String> {
    let exe = env::current_exe()?.to_string_lossy().into_owned();
    let check = crate::config::tuning()
        .run
        .as_ref()
        .map_or_else(String::new, |_| prompts::build_check_prompt(&exe));
    let report = prompts::build_report_prompt(branch, &exe, &check);
    let system = if is_prepared(branch) {
        prompts::build_prepared_prompt(&report, branch, &exe)
    } else {
        crate::config::tuning()
            .prompts
            .get("worktree")
            .map(|prompt| format!("{report}\n\n{prompt}"))
            .unwrap_or(report)
    };
    let omp = rex::new_window(
        &tab_label(branch, is_prepared(branch)),
        path,
        &plugin::omp(&system, prompt)?
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    )?;
    rex::rename_block(&omp, AGENT)?;
    if let Some(block) = rex::blocks()?
        .into_iter()
        .find(|block| block.block_id == omp)
    {
        git::set_branch_config(branch, git::TAB, &block.window_id)?;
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
        (git::DESCRIPTION, request.task),
        (git::TICKET, request.ticket),
        (git::PREPARED, request.prepare.then_some("true")),
    ]
    .into_iter()
    .filter_map(|(key, value)| Some((key, value?)))
    .try_for_each(|(key, value)| git::set_branch_config(branch, key, value))?;
    let prompt = prompts::build_work_prompt(request.task, request.ticket);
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

pub fn get_start_plan(notion: Option<&Notion>, url: &str) -> Result<Option<ticket::Plan>> {
    notion
        .filter(|notion| !notion.is_off())
        .map(|notion| ticket::start_plan(notion, url))
        .transpose()
        .map(Option::flatten)
}

pub fn new(request: &Request, notion: Option<&Notion>, yes: bool) -> Result<()> {
    let plan = request
        .ticket
        .filter(|_| !request.prepare)
        .map(|url| get_start_plan(notion, url))
        .transpose()?
        .flatten();
    let approved = plan
        .as_ref()
        .map(|plan| prompt::approve(&plan.question(), yes))
        .transpose()?
        .unwrap_or(false);
    let created = create(request)?;
    if let Some(warning) = created.warning {
        eprintln!("rexomp: {warning}");
    }
    println!("{}", created.path);
    match (plan, notion) {
        (Some(plan), Some(notion)) if approved => println!("{}", ticket::apply(notion, &plan)?),
        (Some(_), _) => println!("Nothing written."),
        _ => {}
    }
    Ok(())
}
