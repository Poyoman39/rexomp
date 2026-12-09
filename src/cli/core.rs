//! `rexomp core run|status|stop` (§5.1, §21.2 phase 1).

use std::fs::OpenOptions;
use std::io::IsTerminal;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Mutex;
use std::time::Duration;

use clap::Subcommand;
use rexomp_client::core::{CoreProcess, Stopped};
use rexomp_core::actor::{Core, Exit};
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::paths::StateDir;
use rexomp_store::status::{CoreStatus, StatusReport};
use serde::Serialize;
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
                "rexomp core running (pid {}), state {}, log {}",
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
        super::trigger::TriggerCli::setup(),
    ) {
        Ok(Exit::Lost | Exit::Stopped | Exit::Idle) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!("{error}");
            Shared::fail(error)
        }
    }
}

fn status(dir: &StateDir) -> ExitCode {
    match CoreSection::read(dir) {
        Ok(section) => {
            for line in section.lines() {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => Shared::fail(error),
    }
}

/// What `core status` prints and `doctor` reports: read from the state dir, plus the core's own
/// answer when it gives one within the socket deadline.
#[derive(Serialize)]
pub struct CoreSection {
    pub process: CoreProcessState,
    #[serde(skip)]
    pub state_dir: PathBuf,
    pub pending: usize,
    pub oldest_pending_age_ms: Option<u64>,
    pub last_applied: Option<Applied>,
    pub rejected: Vec<Rejected>,
    pub last_error: Option<String>,
}

#[derive(Serialize, PartialEq, Eq, Debug)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CoreProcessState {
    Running {
        pid: u32,
        version: String,
        subscribers: usize,
        masters: usize,
    },
    /// A live leader pid whose socket did not answer.
    Unresponsive {
        pid: u32,
    },
    Offline,
}

#[derive(Serialize)]
pub struct Applied {
    pub seq: u64,
    pub op: String,
    pub id: String,
    pub age_ms: u64,
}

#[derive(Serialize)]
pub struct Rejected {
    pub id: String,
    pub op: String,
    pub reason: String,
}

impl CoreSection {
    pub fn read(dir: &StateDir) -> Result<CoreSection, String> {
        let report = CoreStatus::read(dir).map_err(|error| error.to_string())?;
        let live = rexomp_client::rpc::Core::status(dir);
        let process = match live {
            Some(live) => CoreProcessState::Running {
                pid: live.pid,
                version: live.version,
                subscribers: live.subscribers,
                masters: live.masters,
            },
            None => match CoreProcess::running(dir) {
                Some(pid) => CoreProcessState::Unresponsive { pid },
                None => CoreProcessState::Offline,
            },
        };
        Ok(Self::of(
            process,
            dir.path().to_owned(),
            report,
            SystemClock.millis(),
        ))
    }

    pub fn of(
        process: CoreProcessState,
        state_dir: PathBuf,
        report: StatusReport,
        now: u64,
    ) -> CoreSection {
        CoreSection {
            process,
            state_dir,
            pending: report.pending,
            oldest_pending_age_ms: report
                .oldest_pending
                .map(|oldest| now.saturating_sub(oldest.millis())),
            last_applied: report.last_applied.map(|entry| Applied {
                seq: entry.seq,
                op: entry.intent.op.name().to_owned(),
                id: entry.intent.id.to_string(),
                age_ms: now.saturating_sub(entry.intent.at),
            }),
            rejected: report
                .rejected
                .into_iter()
                .map(|(id, rejected)| Rejected {
                    id: id.to_string(),
                    op: rejected.intent["op"]["type"]
                        .as_str()
                        .unwrap_or("?")
                        .to_owned(),
                    reason: rejected.reason,
                })
                .collect(),
            last_error: report.last_error,
        }
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![match &self.process {
            CoreProcessState::Running {
                pid,
                version,
                subscribers,
                masters,
            } => format!(
                "core        running (pid {pid}, v{version}, {subscribers} subscribers, {masters} masters)"
            ),
            CoreProcessState::Unresponsive { pid } => {
                format!("core        running (pid {pid}) but not answering on its socket")
            }
            CoreProcessState::Offline => "core        not running".to_owned(),
        }];
        if !matches!(self.process, CoreProcessState::Running { .. }) {
            lines.push(format!(
                "dashboard   core offline · {} pending",
                self.pending
            ));
        }
        lines.push(format!("state       {}", self.state_dir.display()));
        lines.push(match self.oldest_pending_age_ms {
            Some(age) => format!(
                "pending     {}, oldest {} ago",
                self.pending,
                Shared::age(age)
            ),
            None => "pending     0".to_owned(),
        });
        lines.push(match &self.last_applied {
            Some(applied) => format!(
                "applied     #{} {} {}, {} ago",
                applied.seq,
                applied.op,
                applied.id,
                Shared::age(applied.age_ms)
            ),
            None => "applied     none yet".to_owned(),
        });
        lines.push(format!("rejected    {}", self.rejected.len()));
        for rejected in self.rejected.iter().rev().take(5) {
            lines.push(format!(
                "  {} {}: {}",
                rejected.id, rejected.op, rejected.reason
            ));
        }
        lines.push(format!(
            "last error  {}",
            self.last_error.as_deref().unwrap_or("none")
        ));
        lines
    }

    /// What is wrong now; history (rejected intents, the last error) is shown, not counted.
    pub fn problems(&self) -> Vec<String> {
        match &self.process {
            CoreProcessState::Unresponsive { pid } => vec![format!(
                "the core (pid {pid}) does not answer on its socket: `rexomp core stop`, the next command starts a new one"
            )],
            CoreProcessState::Running { version, .. }
                if CoreProcess::is_older(rexomp_proto::rpc::Version::CURRENT.major, version) =>
            {
                vec![format!(
                    "the core runs v{version}, older than this rexomp v{}: `rexomp core stop`, the next command starts the new one",
                    env!("CARGO_PKG_VERSION")
                )]
            }
            CoreProcessState::Offline if self.pending > 0 => vec![format!(
                "the core is offline with {} pending intents: `rexomp core run` runs it in the foreground and shows why it stops",
                self.pending
            )],
            _ => Vec::new(),
        }
    }
}

pub(super) fn stop(dir: &StateDir) -> ExitCode {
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
