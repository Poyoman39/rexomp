use crate::rex::{Block, Window};
use crate::{Result, first_start, git, plugin, rex, worktree};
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
    if stale.is_empty() {
        println!("Nothing to clean.");
        return Ok(());
    }
    stale
        .iter()
        .try_for_each(|branch| worktree::forget_tab(branch))?;
    println!(
        "{} closed outside Rexomp; their links were removed. Reopen them from the preview with Enter.",
        tabs(stale.len())
    );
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
    let omp = plugin::omp(
        &format!(
            "You are the Rexomp director of this project. You never write, edit or fix code yourself, not even a one-line change. You manage worktrees and tasks only. To start any piece of work, use `/rexomp:new-worktree <task>`, or run `{exe} worktree new <branch> --task \"<task>\"`: it creates a git worktree on a new branch and opens a Rex tab with its own omp agent, where the work happens. Work tabs send you their reports by typing them into your pane: read them and keep the user informed.\n\nLines starting with `[assistant]` are typed into your pane by Rexomp's assistant. Handle them yourself, without asking the user:\n- A new Notion ticket, or a Slack message that reports a bug or asks for a fix: start a prepared worktree with `{exe} worktree new <branch> --prepare --task \"<the task in one or two sentences, with the link>\"`, adding `--ticket <url>` for a Notion ticket. Pick the branch name yourself: `<type>/<id>-<slug>`, 3 to 6 lowercase ASCII words, at most 50 characters. Then tell the user in one line what you started and why.\n- Any other Slack message (a question, chatter): summarize it to the user in one line, without a worktree.\n- When the line shows the prepared worktrees at their maximum, or the command refuses for that reason, list the item to the user as pending instead."
        ),
        None,
    )?;
    Err(Command::new(&omp[0]).args(&omp[1..]).exec().into())
}
