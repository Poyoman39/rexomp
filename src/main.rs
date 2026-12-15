use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod cli;

use cli::legacy::Legacy;

/// Your AI dev workspace in Rex: a master agent per project, rexompTabs in their own worktrees,
/// one shared memory and a dashboard you can reshape.
#[derive(Parser)]
#[command(
    name = "rexomp",
    version = concat!(env!("CARGO_PKG_VERSION"), " — ", env!("REXOMP_RELEASE_NAME"))
)]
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
    Doctor(cli::doctor::Args),
    Memory(cli::memory::Args),
    Import(cli::import::Args),
    Project(cli::project::Args),
    Plugin(cli::plugin::Args),
    Trigger(cli::trigger::Args),
    #[command(about = "Review this repo's .rexomp/ scripts and let them run")]
    Trust,
    #[command(flatten)]
    Lifecycle(cli::lifecycle::LifecycleCommand),
    #[command(flatten)]
    Panes(cli::panes::PaneCommand),
    /// Update rexomp to the newest release of its channel now; a launch does it in the background
    #[command(alias = "upgrade")]
    Update(cli::update::Args),
    #[command(
        about = "Update rexomp, wait for working agents to finish, then restart the core, the masters, their dashboards and the active rexompTabs"
    )]
    Restart(cli::update::RestartArgs),
    /// What changed in this version (and since rexomp 0.x)
    #[command(name = "whats-new")]
    WhatsNew {
        #[arg(
            long,
            help = "Open it full screen in a pane beside the master and return at once."
        )]
        pane: bool,
    },
    /// `rexomp <plugin> <command>`: a command an enabled plugin contributes.
    #[command(external_subcommand)]
    External(Vec<String>),
}

fn main() -> ExitCode {
    let argv = match Legacy::translate(std::env::args_os().collect()) {
        Legacy::Run(argv, hint) => {
            if let Some(hint) = hint {
                eprintln!("rexomp: {hint}");
            }
            argv
        }
        Legacy::Gone(message) => {
            eprintln!("rexomp: {message}");
            return ExitCode::FAILURE;
        }
    };
    let Some(command) = Cli::parse_from(argv).command else {
        return cli::lifecycle::launch();
    };
    match command {
        Command::Config(args) => cli::config::run(args),
        Command::Core(args) => cli::core::run(args),
        Command::Debug(args) => cli::debug::run(args),
        Command::Doctor(args) => cli::doctor::Doctor::run(args),
        Command::Memory(args) => cli::memory::run(args),
        Command::Import(args) => cli::import::run(args),
        Command::Project(args) => cli::project::run(args),
        Command::Plugin(args) => cli::plugin::run(args),
        Command::Trigger(args) => cli::trigger::run(args),
        Command::Trust => cli::trust::run(),
        Command::Lifecycle(command) => cli::lifecycle::run(command),
        Command::Panes(command) => cli::panes::run(command),
        Command::Update(args) => cli::update::UpdateCli::run(args),
        Command::Restart(args) => cli::update::UpdateCli::restart(args),
        Command::WhatsNew { pane } => cli::update::UpdateCli::whats_new(pane),
        Command::External(args) => cli::plugin::PluginCli::external(args),
    }
}
