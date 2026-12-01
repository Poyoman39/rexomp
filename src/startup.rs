use crate::rex::{Block, Window};
use crate::{Result, first_start, git, github, plugin, prompt, prompts, rex, worktree};
use std::env;
use std::os::unix::process::CommandExt;
use std::process::Command;

const SUFFIX: &str = " - rexomp";

struct State {
    set_up: bool,
    director: Option<Block>,
    preview: Option<Block>,
    old_main: Vec<Window>,
    stale_tabs: Vec<String>,
}

fn state(here: Option<&str>) -> Result<State> {
    let set_up = rex::session_label()?.ends_with(SUFFIX);
    let blocks = rex::blocks()?;
    let director = blocks
        .iter()
        .find(|block| block.label == "Director")
        .cloned();
    let preview = blocks
        .iter()
        .find(|block| block.label == "Preview")
        .cloned();
    let main_window = director
        .as_ref()
        .map(|block| block.window_id.as_str())
        .or(here);
    let project = git::root().map(|root| git::project_name(&root)).ok();
    let names: Vec<String> = project
        .iter()
        .flat_map(|project| [main_label(project), format!("★ {project}")])
        .collect();
    let old_main = rex::windows()?
        .into_iter()
        .filter(|window| {
            names.contains(&window.label) && Some(window.window_id.as_str()) != main_window
        })
        .collect();
    Ok(State {
        set_up,
        director,
        preview,
        old_main,
        stale_tabs: worktree::stale_tabs()?,
    })
}

fn tabs(count: usize) -> String {
    if count == 1 {
        "1 worktree tab was".to_owned()
    } else {
        format!("{count} worktree tabs were")
    }
}

fn note(line: &str) {
    eprintln!("\x1b[2m{line}\x1b[0m");
}

fn diagnose(state: &State) -> Vec<String> {
    [
        (state.set_up && state.director.is_none()).then(|| {
            "The director pane of this session was closed: run \"rexomp\" (or \"rexomp repair\") in a pane of this session to set it up again.".to_owned()
        }),
        (!state.stale_tabs.is_empty()).then(|| {
            format!(
                "{} closed outside Rexomp: run \"rexomp clean\" to remove their links, then reopen them from the preview with Enter.",
                tabs(state.stale_tabs.len())
            )
        }),
    ]
    .into_iter()
    .flatten()
    .chain(state.old_main.iter().map(|window| {
        format!(
            "An old main tab \"{}\" is still open. Rexomp leaves what runs in it alone; close it yourself when you no longer need it.",
            window.label
        )
    }))
    .collect()
}

pub fn doctor() -> Result<()> {
    let issues = diagnose(&state(None)?);
    if issues.is_empty() {
        println!("Everything looks fine.");
    }
    issues.iter().for_each(|issue| println!("{issue}"));
    Ok(())
}

pub fn clean() -> Result<()> {
    let stale = worktree::stale_tabs()?;
    stale
        .iter()
        .try_for_each(|branch| worktree::forget_tab(branch))?;
    if !stale.is_empty() {
        println!(
            "{} closed outside Rexomp; their links were removed. Reopen them from the preview with Enter.",
            tabs(stale.len())
        );
    }
    let merged: Vec<(String, String)> = git::worktrees()?
        .into_iter()
        .skip(1)
        .filter_map(|found| Some((found.branch?, found.path)))
        .filter(|(branch, _)| github::pr(branch).is_some_and(|pr| pr.is_merged()))
        .collect();
    if stale.is_empty() && merged.is_empty() {
        println!("Nothing to clean.");
    }
    merged
        .iter()
        .try_for_each(|(branch, path)| clean_merged(branch, path))
}

fn get_keep_reason(path: &str) -> Option<String> {
    match (git::uncommitted(path), git::unpushed(path)) {
        (Err(error), _) => Some(format!("its status cannot be read ({error})")),
        (Ok(count), _) if count > 0 => Some(format!("it has {count} uncommitted files")),
        (_, None) => Some("it has no upstream".to_owned()),
        (_, Some(count)) if count > 0 => Some(format!("it has {count} unpushed commits")),
        _ => None,
    }
}

fn clean_merged(branch: &str, path: &str) -> Result<()> {
    if let Some(reason) = get_keep_reason(path) {
        println!("Kept {branch}: its PR is merged but {reason}.");
        return Ok(());
    }
    if !prompt::confirm(&format!(
        "PR of {branch} is merged. Remove its worktree, branch and tab?"
    )) {
        return Ok(());
    }
    if let Some(window) = worktree::tab(branch)? {
        rex::close_window(&window)?;
    }
    git::remove_worktree(path, false)?;
    git::delete_branch(branch)?;
    println!("Removed {branch}.");
    Ok(())
}

fn main_label(project: &str) -> String {
    format!("{}{project}", crate::config::tuning().ui.main_tab_prefix)
}

fn name_main_tab(window: &str, project: &str) -> Result<()> {
    let label = main_label(project);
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
    let here = rex::blocks()?
        .into_iter()
        .find(|found| found.block_id == block)
        .map(|found| found.window_id);
    let state = state(here.as_deref())?;
    let root = git::root()?;
    let project = git::project_name(&root);
    if state.set_up
        && let Some(director) = state
            .director
            .as_ref()
            .filter(|found| found.block_id != block)
    {
        name_main_tab(&director.window_id, &project)?;
        return rex::focus(&director.window_id);
    }
    if state.set_up {
        note("The director pane of this session was closed, so Rexomp set it up again here.");
    }
    if !state.stale_tabs.is_empty() {
        state
            .stale_tabs
            .iter()
            .try_for_each(|branch| worktree::forget_tab(branch))?;
        note(&format!(
            "{} closed outside Rexomp; their links were removed. Reopen them from the preview with Enter.",
            tabs(state.stale_tabs.len())
        ));
    }
    state.old_main.iter().for_each(|window| {
        note(&format!(
            "An old main tab \"{}\" is still open. Rexomp left what runs in it alone; close it yourself, or run \"rexomp doctor\" to see what else is left.",
            window.label
        ))
    });
    let exe = env::current_exe()?.to_string_lossy().into_owned();
    if !config_found && first_start::run()? {
        rex::new_window("Setup", &root.to_string_lossy(), &[&exe, "setup"])?;
    }
    rex::rename_session(&format!("{project}{SUFFIX}"))?;
    rex::rename_block(&block, "Director")?;
    if let Some(window) = &here {
        name_main_tab(window, &project)?;
    }
    if state.preview.is_some() {
        note("The preview pane was still running, so Rexomp kept it.");
    } else {
        rex::split(
            &block,
            "right",
            crate::config::tuning().preview.width_percent,
            "Preview",
            &root.to_string_lossy(),
            false,
            &[&exe, "preview"],
        )?;
    }
    let omp = plugin::omp(&prompts::build_director_prompt(&exe), None)?;
    Err(Command::new(&omp[0]).args(&omp[1..]).exec().into())
}
