pub(super) mod guard;

use std::io::{self, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;

use clap::Subcommand;
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;
use serde::Serialize;

use self::guard::{GuardAgent, GuardScope};
use super::shared::Shared;

#[derive(Subcommand)]
pub enum BridgeCommand {
    #[command(name = "_inbox", hide = true)]
    Inbox {
        #[command(subcommand)]
        step: InboxStep,
    },
    #[command(name = "_guard", hide = true)]
    Guard {
        #[arg(long)]
        tool: String,
        #[arg(long)]
        command: Option<String>,
        #[arg(long, value_enum, default_value_t)]
        agent: GuardAgent,
        #[arg(last = true)]
        paths: Vec<String>,
    },
    #[command(name = "_link", hide = true)]
    Link,
}

#[derive(Subcommand)]
pub enum InboxStep {
    Claim,
    Done {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    Hold {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    Release,
    Recover {
        #[arg(long)]
        transcript: PathBuf,
    },
    Requested,
}

#[derive(Serialize)]
struct Ping {
    id: String,
    text: String,
}

pub struct AgentBridge;

impl AgentBridge {
    pub fn run(command: BridgeCommand) -> ExitCode {
        match command {
            BridgeCommand::Inbox { step } => Self::inbox(step),
            BridgeCommand::Guard {
                tool,
                command,
                agent,
                paths,
            } => Self::guard(&tool, command.as_deref(), agent, &paths),
            BridgeCommand::Link => Self::link(),
        }
    }

    fn env(name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|value| !value.is_empty())
    }

    fn inbox(step: InboxStep) -> ExitCode {
        let dir = match Shared::state_dir() {
            Ok(dir) => dir,
            Err(error) => return Shared::fail(error),
        };
        let Some(block) = Self::env("REX_BLOCK") else {
            return Shared::fail("REX_BLOCK is not set");
        };
        let target = match (
            Self::env("REXOMP_ROLE").as_deref(),
            Self::env("REXOMP_SLUG"),
        ) {
            (Some("rexomp_tab"), Some(slug)) => InboxTarget::Tab(slug),
            _ => InboxTarget::Masters,
        };
        let done = match step {
            InboxStep::Claim => Self::claim(&dir, &target, &block).and_then(|pings| {
                serde_json::to_string(&pings)
                    .map(|json| println!("{json}"))
                    .map_err(|error| error.to_string())
            }),
            InboxStep::Done { ids } => ids.iter().try_for_each(|id| {
                Inbox::done_in(&dir, &target, &block, id).map_err(|error| error.to_string())
            }),
            InboxStep::Hold { ids } => ids.iter().try_for_each(|id| {
                Inbox::hold_in(&dir, &target, &block, id).map_err(|error| error.to_string())
            }),
            InboxStep::Release => Inbox::release_held_in(&dir, &target, &block)
                .map(|count| println!("{count}"))
                .map_err(|error| error.to_string()),
            InboxStep::Recover { transcript } => {
                Inbox::recover_in(&dir, &target, &block, Some(&transcript))
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            }
            InboxStep::Requested => {
                return match Inbox::take_delivery_request(&dir, &target, &block) {
                    Ok(true) => ExitCode::SUCCESS,
                    Ok(false) => ExitCode::FAILURE,
                    Err(error) => Shared::fail(error),
                };
            }
        };
        match done {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => Shared::fail(error),
        }
    }

    fn claim(dir: &StateDir, target: &InboxTarget, block: &str) -> Result<Vec<Ping>, String> {
        let memory = dir.memory();
        let tab = matches!(target, InboxTarget::Tab(_));
        Ok(Inbox::pending_in(dir, target)
            .map_err(|error| error.to_string())?
            .into_iter()
            .filter_map(|id| match Inbox::claim_in(dir, target, block, &id) {
                Ok(Some(message)) => Some(Ping {
                    text: message.ping_text(&memory, tab),
                    id,
                }),
                Ok(None) => None,
                Err(_) => {
                    let _ = Inbox::release_in(dir, target, block, &id);
                    None
                }
            })
            .collect())
    }

    fn guard(tool: &str, command: Option<&str>, agent: GuardAgent, paths: &[String]) -> ExitCode {
        let (Some(role), Some(state)) = (Self::env("REXOMP_ROLE"), Self::env("REXOMP_STATE"))
        else {
            return ExitCode::SUCCESS;
        };
        let refusal = match command {
            Some(command) => GuardScope::command_refusal(command, agent),
            None => {
                let cwd = match std::env::current_dir() {
                    Ok(cwd) => cwd,
                    Err(error) => return Shared::fail(format!("current dir: {error}")),
                };
                GuardScope {
                    role,
                    root: Self::env("REXOMP_ROOT_PATH").map(PathBuf::from),
                    memory: StateDir::new(state).memory(),
                    cwd,
                    slug: Self::env("REXOMP_SLUG"),
                    parent: Self::env("REXOMP_PARENT"),
                    config: Self::env("REXOMP_CONFIG_DIR").map(PathBuf::from),
                    home: std::env::home_dir(),
                    agent,
                }
                .write_refusal(tool, paths)
            }
        };
        match refusal {
            Some(reason) => {
                println!("{reason}");
                ExitCode::from(2)
            }
            None => ExitCode::SUCCESS,
        }
    }

    fn link() -> ExitCode {
        let Some(socket) = Self::env("REXOMP_SOCKET") else {
            return Shared::fail("REXOMP_SOCKET is not set");
        };
        let (stream, writer) = match UnixStream::connect(&socket)
            .and_then(|stream| stream.try_clone().map(|writer| (stream, writer)))
        {
            Ok(pair) => pair,
            Err(error) => return Shared::fail(format!("core socket {socket}: {error}")),
        };
        thread::spawn(move || {
            let _ = io::copy(&mut io::stdin().lock(), &mut &writer);
            let _ = writer.shutdown(Shutdown::Both);
        });
        let mut stdout = io::stdout().lock();
        match io::copy(&mut &stream, &mut stdout).and_then(|_| stdout.flush()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => Shared::fail(format!("core socket {socket}: {error}")),
        }
    }
}
