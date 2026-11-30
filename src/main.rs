mod config;
mod first_start;
mod git;
mod github;
mod notion;
mod persona;
mod plugin;
mod preview;
mod rex;
mod setup;
mod startup;
mod todo;
mod ui;
mod update;
mod whats_new;
mod work;
mod worktree;
mod zed;

use clap::{Parser, Subcommand};
use std::error::Error;
use std::process::{Command, ExitCode};

type Result<T, E = Box<dyn Error>> = std::result::Result<T, E>;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    #[command(about = "Show the Notion tickets and the worktrees")]
    Preview,
    #[command(about = "Manage worktrees")]
    Worktree {
        #[command(subcommand)]
        action: WorktreeAction,
    },
    #[command(about = "Type a message into the director pane")]
    Report {
        #[arg(required = true)]
        message: Vec<String>,
    },
    #[command(about = "Let an agent set up Notion and write ~/.rexomp")]
    Setup,
    #[command(about = "Show a live summary of the work in this worktree")]
    Status,
}

#[derive(Subcommand)]
enum WorktreeAction {
    #[command(about = "Create a worktree on a new branch and open it in a new tab")]
    New {
        branch: String,
        #[arg(long, help = "First message for the new tab's omp")]
        task: Option<String>,
        #[arg(long, help = "Notion ticket URL of this work")]
        ticket: Option<String>,
    },
}

fn run(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("{program}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn execute(action: Option<Action>) -> Result<()> {
    let config = config::load()?;
    persona::select(config.as_ref().and_then(|config| config.persona.as_ref()));
    let editor = config
        .as_ref()
        .map_or_else(|| "zed".to_owned(), config::Config::editor);
    let zed_tasks = config
        .as_ref()
        .and_then(|config| config.worktree.as_ref()?.init.as_ref()?.zed_tasks.clone());
    match action {
        None => startup::run(config.is_some()),
        Some(Action::Preview) => {
            preview::run(config.and_then(|config| config.notion), zed_tasks, editor)
        }
        Some(Action::Status) => work::run(editor),
        Some(Action::Worktree {
            action:
                WorktreeAction::New {
                    branch,
                    task,
                    ticket,
                },
        }) => worktree::new(
            &branch,
            zed_tasks.as_deref(),
            task.as_deref(),
            ticket.as_deref(),
        ),
        Some(Action::Report { message }) => rex::send(
            &rex::director()?
                .ok_or("no Director pane in this Rex session")?
                .block_id,
            &message.join(" "),
        ),
        Some(Action::Setup) => setup::run(),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if !matches!(cli.action, Some(Action::Preview | Action::Status)) {
        update::run();
    }
    execute(cli.action).map_or_else(
        |error| {
            eprintln!("rexomp: {error}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}
