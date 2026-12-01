use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod cli;

/// Development build of rexomp's next architecture (docs/architecture.md).
#[derive(Parser)]
#[command(name = "rexomp-next", version)]
struct Cli {
    /// Without a command: show this project's master, or start one in this Rex pane.
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    Config(cli::config::Args),
    Core(cli::core::Args),
    Debug(cli::debug::Args),
    Memory(cli::memory::Args),
    Import(cli::import::Args),
    Project(cli::project::Args),
    #[command(flatten)]
    Lifecycle(cli::lifecycle::LifecycleCommand),
    #[command(flatten)]
    Panes(cli::panes::PaneCommand),
}

fn main() -> ExitCode {
    let Some(command) = Cli::parse().command else {
        return cli::lifecycle::launch();
    };
    match command {
        Command::Config(args) => cli::config::run(args),
        Command::Core(args) => cli::core::run(args),
        Command::Debug(args) => cli::debug::run(args),
        Command::Memory(args) => cli::memory::run(args),
        Command::Import(args) => cli::import::run(args),
        Command::Project(args) => cli::project::run(args),
        Command::Lifecycle(command) => cli::lifecycle::run(command),
        Command::Panes(command) => cli::panes::run(command),
    }
}
