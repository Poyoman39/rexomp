use std::process::ExitCode;

use clap::{CommandFactory, Parser, Subcommand, error::ErrorKind};
use rexomp_rex::resume::ResumeToken;

mod cli;

/// Your AI dev workspace in Rex: a master agent per project, rexompTabs in their own worktrees,
/// one shared memory and a dashboard you can reshape.
#[derive(Parser)]
#[command(
    name = "rexomp",
    version = concat!(
        env!("CARGO_PKG_VERSION"),
        " — ",
        env!("REXOMP_RELEASE_NAME")
    ),
    override_usage = "rexomp [OPTIONS]\n       rexomp <COMMAND>"
)]
struct Cli {
    #[command(flatten)]
    master: cli::lifecycle::MasterArgs,
    /// Without a command: start a new master for this project.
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
    Project(cli::project::Args),
    Plugin(cli::plugin::Args),
    Trigger(cli::trigger::Args),
    Sub(cli::sub::Args),
    #[command(name = "_sub", hide = true)]
    SubRun {
        id: String,
    },
    #[command(about = "Review this repo's .rexomp/ scripts and let them run")]
    Trust,
    /// Let Rex reopen your masters and rexompTabs after its server restarts: adds one trust rule
    /// to Rex's config file, once you agree
    #[command(name = "rex-trust")]
    RexTrust,
    #[command(name = "_restore", hide = true)]
    Restore,
    #[command(name = "_restore-pane", hide = true)]
    RestorePane,
    #[command(flatten)]
    Lifecycle(cli::lifecycle::LifecycleCommand),
    #[command(flatten)]
    Panes(cli::panes::PaneCommand),
    #[command(flatten)]
    Bridge(cli::agent_bridge::BridgeCommand),
    #[command(name = "_codex", hide = true)]
    Codex(cli::codex::Args),
    #[command(name = "_codex-hook", hide = true)]
    CodexHook,
    #[command(name = "_agy", hide = true)]
    Agy(cli::agy::Args),
    #[command(name = "_agy-hook", hide = true)]
    AgyHook,
    /// Update rexomp to the newest release of its channel now; a launch does it in the background
    Update(cli::update::Args),
    #[command(
        about = "Update rexomp, wait for working agents to finish, then restart the core, the masters, their dashboards and the active rexompTabs"
    )]
    Restart(cli::update::RestartArgs),
    /// What changed in this version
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

impl Cli {
    /// What Rex runs to bring this process's pane back after its server restarted; `None` leaves
    /// a shell there.
    fn resume_command(&self) -> Option<&'static str> {
        use cli::lifecycle::LifecycleCommand::{Master, Resume, Run, RunAgent};
        match &self.command {
            None
            | Some(Command::Restore)
            | Some(Command::Lifecycle(Master { .. } | Resume { .. } | Run { .. })) => {
                Some(ResumeToken::AGENT)
            }
            Some(
                Command::SubRun { .. }
                | Command::RestorePane
                | Command::Panes(cli::panes::PaneCommand::Host { .. }),
            ) => Some(ResumeToken::PANE),
            // The other agents it runs are in a pane with a host, but an ask one.
            Some(Command::Lifecycle(RunAgent { role, .. })) if role == "dashboard" => {
                Some(ResumeToken::PANE)
            }
            _ => None,
        }
    }
}

fn main() -> ExitCode {
    // SAFETY: nothing has started a thread yet.
    let resume = unsafe { ResumeToken::take() };
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if error.kind() == ErrorKind::DisplayVersion => {
            let _ = error.print();
            cli::version::print_details();
            return ExitCode::SUCCESS;
        }
        Err(error) => error.exit(),
    };
    if let Some(reason) = cli::sandbox::command_refusal() {
        eprintln!("rexomp: {reason}");
        return ExitCode::FAILURE;
    }
    if let (Some(token), Some(command)) = (resume, cli.resume_command()) {
        token.report(command);
    }
    let Some(command) = cli.command else {
        return cli::lifecycle::launch(&cli.master);
    };
    // Not `args_conflicts_with_subcommands`: it lets a plugin's command through, and says that
    // rexomp's own are not recognized.
    if cli.master.given() {
        Cli::command()
            .error(
                ErrorKind::ArgumentConflict,
                "--agent, --model and --effort start a new master: they take no command",
            )
            .exit();
    }
    match command {
        Command::Config(args) => cli::config::run(args),
        Command::Core(args) => cli::core::run(args),
        Command::Debug(args) => cli::debug::run(args),
        Command::Doctor(args) => cli::doctor::Doctor::run(args),
        Command::Memory(args) => cli::memory::run(args),
        Command::Project(args) => cli::project::run(args),
        Command::Plugin(args) => cli::plugin::run(args),
        Command::Trigger(args) => cli::trigger::run(args),
        Command::Sub(args) => cli::sub::run(args),
        Command::SubRun { id } => cli::sub::launch(&id),
        Command::Trust => cli::trust::run(),
        Command::RexTrust => cli::restore::RestoreCli::trust(),
        Command::Restore => cli::restore::RestoreCli::agent(),
        Command::RestorePane => cli::restore::RestoreCli::pane(),
        Command::Lifecycle(command) => {
            cli::codex::relay::forward().unwrap_or_else(|| cli::lifecycle::run(command))
        }
        Command::Panes(command) => cli::panes::run(command),
        Command::Bridge(command) => cli::agent_bridge::AgentBridge::run(command),
        Command::Codex(args) => cli::codex::run(args),
        Command::CodexHook => cli::codex_hook::run(),
        Command::Agy(args) => cli::agy::run(args),
        Command::AgyHook => cli::agy_hook::run(),
        Command::Update(args) => cli::update::UpdateCli::run(args),
        Command::Restart(args) => cli::update::UpdateCli::restart(args),
        Command::WhatsNew { pane } => cli::update::UpdateCli::whats_new(pane),
        Command::External(args) => cli::plugin::PluginCli::external(args),
    }
}
