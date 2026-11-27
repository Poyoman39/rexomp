mod git;
mod notion;
mod preview;
mod update;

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
    match action {
        None => {
            println!("Hello, world!");
            Ok(())
        }
        Some(Action::Preview) => preview::run(),
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if !matches!(cli.action, Some(Action::Preview)) {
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
