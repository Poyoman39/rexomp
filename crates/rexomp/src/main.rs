use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod cli;

/// Development build of rexomp's next architecture (docs/architecture.md).
#[derive(Parser)]
#[command(name = "rexomp-next", version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    Config(cli::config::Args),
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Config(args) => cli::config::run(args),
    }
}
