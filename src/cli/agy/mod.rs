//! `rexomp _agy`: creates or finds the agy session, opens it in agy's own TUI on this terminal and
//! delivers the pane's inbox while it runs (§14.8).

mod acp;
mod conversation;
mod flags;
mod package;
mod queue;
pub(super) mod shown;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::{Mutex, PoisonError};

use rexomp_agent::AgentKind;
use rexomp_agent::agy::Agy;
use rexomp_client::core::CoreProcess;

use self::conversation::Conversation;
use self::flags::Tui;
use self::package::Package;
use self::queue::AgyQueue;
use super::agy_hook::AgyHook;
use super::current_session::CurrentSession;
use super::delivery::{self, Queue};
use super::hook_kit::files::SessionFiles;
use super::mailbox::{self, Pane};
use super::shared::Shared;

const LOG: &str = "agy.log";
/// The hook's: the folder no agent may write, and whether this agent runs without the sandbox.
const PACKAGE_ENV: &str = "REXOMP_AGY_PACKAGE";
const SANDBOX_ENV: &str = "REXOMP_AGY_SANDBOX";
/// agy's own log of this launch, which says what its TUI shows.
const LOG_ENV: &str = "REXOMP_AGY_LOG";
/// What the wrap instructions name for the summary's last line.
const SESSION_ENV: &str = "PI_SESSION_ID";

#[derive(clap::Args)]
pub struct Args {
    #[arg(long)]
    role: String,
    #[arg(long)]
    prompt: PathBuf,
    #[arg(long)]
    package: PathBuf,
    #[arg(long)]
    model: Option<String>,
    #[arg(long)]
    effort: Option<String>,
    #[arg(long)]
    resume: Option<String>,
    #[arg(long, allow_hyphen_values = true)]
    message: Option<String>,
}

pub fn run(args: Args) -> ExitCode {
    start(&args).unwrap_or_else(Shared::fail)
}

fn start(args: &Args) -> Result<ExitCode, String> {
    let agy = Agy::binary().ok_or("agy is not installed: not on PATH")?;
    let prompt = fs::read_to_string(&args.prompt)
        .map_err(|error| format!("{}: {error}", args.prompt.display()))?;
    let cwd = std::env::current_dir().map_err(|error| format!("current dir: {error}"))?;
    let bin = CoreProcess::binary().map_err(|error| error.to_string())?;
    let home = std::env::home_dir().ok_or("no home directory")?;
    let session = Shared::session().map_err(|failure| failure.message)?;
    let git_configs = flags::git_configs(&home, &session.config_home);
    let pane = Pane::from_env(&args.role);

    acp::check_version(&agy)?;
    let conversation = match &args.resume {
        Some(id) => {
            let conversation = Conversation::new(home, id.clone());
            conversation.check()?;
            conversation
        }
        None => Conversation::new(home, acp::create(&agy, &cwd)?),
    };
    let id = conversation.id.as_str();
    let permissions = flags::user_permissions(&conversation.data)?;

    let files = SessionFiles::new(&session.dir, AgentKind::Agy, id)
        .ok_or_else(|| format!("not an agy session id: {id}"))?;
    let package = Package {
        bin: &bin,
        prompt: &prompt,
        shared: &args.package,
        commands: &session.plugins.slash_commands(),
    }
    .write(&files.path(""))
    .map_err(|error| format!("writing agy's files for this session: {error}"))?;

    let cli_log = files.path("cli.log");
    match fs::remove_file(&cli_log) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            return Err(format!("{}: {error}", cli_log.display()));
        }
        _ => {}
    }

    let token = flags::token().map_err(|error| format!("/dev/urandom: {error}"))?;
    let protected = flags::protected(&args.role, &cwd, &session.root);
    let mut command = Command::new(&agy);
    command
        .args(
            Tui {
                token: &token,
                cwd: &cwd,
                package: &package,
                protected: protected.as_deref(),
                git_configs: &git_configs,
                permissions,
                model: args.model.as_deref(),
                effort: args.effort.as_deref(),
                log: &cli_log,
                conversation: id,
                message: args.message.as_deref(),
            }
            .argv(),
        )
        .env(PACKAGE_ENV, &package)
        .env(LOG_ENV, &cli_log)
        .env(SESSION_ENV, id)
        .env_remove(SANDBOX_ENV);
    if protected.is_none() {
        command.env(SANDBOX_ENV, "off");
    }

    let current = conversation.session();
    let queue = AgyQueue::new(agy, conversation.clone(), cli_log, token, pane.clone());
    queue.withdraw()?;
    let log = |text: &str| mailbox::log(&session.dir, LOG, text);
    if let Some(pane) = &pane {
        pane.register(&session, id, &current.transcript, log);
    }
    AgyHook::opening(&session.dir, id);
    // Subagents of a conversation the user left still run.
    let seen = Mutex::new(vec![id.to_owned()]);
    let switched = |old: &CurrentSession, new: &CurrentSession| {
        AgyHook::switched(&session.dir, &old.id, &new.id);
        if let Some(pane) = &pane {
            pane.record_session(&session, new, log);
        }
        let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
        if !seen.contains(&new.id) {
            seen.push(new.id.clone());
        }
    };
    let result = delivery::attend(&mut command, pane.as_ref(), current, queue, switched, log);
    for id in seen.into_inner().unwrap_or_else(PoisonError::into_inner) {
        AgyHook::end_viewers(&session.dir, &id);
    }
    if let Some(pane) = &pane {
        pane.report_idle();
    }
    result
        .map(|(code, _)| ExitCode::from(u8::try_from(code).unwrap_or(1)))
        .map_err(|error| format!("cannot run agy: {error}"))
}
