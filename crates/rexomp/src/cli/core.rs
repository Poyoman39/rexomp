//! `rexomp-next core run|status|stop` (§5.1, §21.2 phase 1).

use std::fs::OpenOptions;
use std::io::IsTerminal;
use std::os::unix::fs::OpenOptionsExt;
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::Duration;

use clap::Subcommand;
use rexomp_client::core::{CoreProcess, Stopped};
use rexomp_client::health::CoreHealth;
use rexomp_core::actor::{Core, Exit};
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::paths::StateDir;
use rexomp_store::status::CoreStatus;
use tracing::Level;

use super::shared::Shared;

const STOP_DEADLINE: Duration = Duration::from_secs(3);

/// The project's core: the only committer of state. Clients never wait for it.
#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: CoreCommand,
}

#[derive(Subcommand)]
enum CoreCommand {
    /// Run the core in the foreground and apply queued intents. If a core already runs for this
    /// project, exit 0 silently.
    Run,
    /// Show whether the core runs, pending and rejected intents, the last applied op and the last
    /// error. Works with the core down.
    Status,
    /// Stop the running core.
    Stop,
}

pub fn run(args: Args) -> ExitCode {
    let dir = match Shared::state_dir() {
        Ok(dir) => dir,
        Err(error) => return Shared::fail(error),
    };
    match args.command {
        CoreCommand::Run => run_core(&dir),
        CoreCommand::Status => status(&dir),
        CoreCommand::Stop => stop(&dir),
    }
}

fn run_core(dir: &StateDir) -> ExitCode {
    if let Err(error) = dir.create() {
        return Shared::fail(error);
    }
    let log = dir.core_log();
    let file = match OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log)
    {
        Ok(file) => file,
        Err(error) => return Shared::fail(format!("{}: {error}", log.display())),
    };
    let level = match std::env::var("REXOMP_LOG").as_deref() {
        Ok("debug") => Level::DEBUG,
        Ok("trace") => Level::TRACE,
        _ => Level::INFO,
    };
    let _ = tracing_subscriber::fmt()
        .with_writer(Mutex::new(file))
        .with_ansi(false)
        .with_max_level(level)
        .try_init();
    let foreground = std::io::stderr().is_terminal();
    let announce = || {
        if foreground {
            eprintln!(
                "rexomp-next core running (pid {}), state {}, log {}",
                std::process::id(),
                dir.path().display(),
                log.display()
            );
        }
    };
    match Core::run(
        dir,
        &SystemClock,
        announce,
        super::plugin::PluginCli::maker(dir),
    ) {
        Ok(Exit::Lost | Exit::Stopped | Exit::Idle) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            Shared::fail(error)
        }
    }
}

fn status(dir: &StateDir) -> ExitCode {
    let report = match CoreStatus::read(dir) {
        Ok(report) => report,
        Err(error) => return Shared::fail(error),
    };
    let now = SystemClock.millis();
    let health = CoreHealth::read(dir);
    match (&health.live, CoreProcess::running(dir)) {
        (Some(live), _) => println!(
            "core        running (pid {}, v{}, {} subscribers, {} masters)",
            live.pid, live.version, live.subscribers, live.masters
        ),
        (None, Some(pid)) => {
            println!("core        running (pid {pid}) but not answering on its socket")
        }
        (None, None) => println!("core        not running"),
    }
    if let Some(banner) = health.banner() {
        println!("dashboard   {banner}");
    }
    println!("state       {}", dir.path().display());
    match report.oldest_pending {
        Some(oldest) => println!(
            "pending     {}, oldest {} ago",
            report.pending,
            Shared::age(now.saturating_sub(oldest.millis()))
        ),
        None => println!("pending     0"),
    }
    match &report.last_applied {
        Some(entry) => println!(
            "applied     #{} {} {}, {} ago",
            entry.seq,
            entry.intent.op.name(),
            entry.intent.id,
            Shared::age(now.saturating_sub(entry.intent.at))
        ),
        None => println!("applied     none yet"),
    }
    println!("rejected    {}", report.rejected.len());
    for (id, rejected) in report.rejected.iter().rev().take(5) {
        let op = rejected.intent["op"]["type"].as_str().unwrap_or("?");
        println!("  {id} {op}: {}", rejected.reason);
    }
    println!(
        "last error  {}",
        report.last_error.as_deref().unwrap_or("none")
    );
    ExitCode::SUCCESS
}

fn stop(dir: &StateDir) -> ExitCode {
    match CoreProcess::stop(dir, STOP_DEADLINE) {
        Ok(Stopped::Stopped(pid)) => {
            println!("core stopped (pid {pid})");
            ExitCode::SUCCESS
        }
        Ok(Stopped::NotRunning) => {
            println!("core not running");
            ExitCode::SUCCESS
        }
        Ok(Stopped::StillRunning(pid)) => Shared::fail(format!(
            "core (pid {pid}) did not stop within {}s",
            STOP_DEADLINE.as_secs()
        )),
        Err(error) => Shared::fail(error),
    }
}
