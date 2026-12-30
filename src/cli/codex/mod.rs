//! `rexomp _codex`: creates or finds the Codex session, opens it in Codex's own TUI on this
//! terminal and, while it runs, delivers the pane's inbox and runs the commands the sandbox
//! cannot (§14.7).

mod flags;
mod queue;
pub mod relay;
pub(super) mod rollout;
pub(super) mod rpc;
mod server;
mod threads;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::thread;
use std::time::SystemTime;

use rexomp_agent::codex::Codex;
use rexomp_agent::subagents::SUB_ENV;
use rexomp_client::core::{CoreProcess, RELAY_ENV};
use rexomp_core::session::Session;
use rexomp_store::clock::SystemClock;
use rexomp_store::paths::StateDir;

use self::flags::{Access, Tui};
use self::queue::CodexQueue;
use self::relay::Relay;
use self::server::Server;
use self::threads::Threads;
use super::codex_hook::{CodexHook, LAUNCHED_ENV};
use super::current_session::CurrentSession;
use super::delivery;
use super::mailbox::{self, Pane, SWEEP};
use super::sandbox::SubRights;
use super::shared::Shared;

const LOG: &str = "codex.log";

#[derive(clap::Args)]
pub struct Args {
    #[arg(long)]
    role: String,
    #[arg(long)]
    prompt: PathBuf,
    /// Not read here: the hook finds the package's command files itself.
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
    /// More `key=value` settings for Codex.
    #[arg(long)]
    config: Vec<String>,
}

pub fn run(args: Args) -> ExitCode {
    start(&args).unwrap_or_else(Shared::fail)
}

fn start(args: &Args) -> Result<ExitCode, String> {
    let codex = Codex::binary()
        .ok_or("Codex is not installed: no `codex` on PATH nor in the ChatGPT app")?;
    let prompt = fs::read_to_string(&args.prompt)
        .map_err(|error| format!("{}: {error}", args.prompt.display()))?;
    let cwd = std::env::current_dir().map_err(|error| format!("current dir: {error}"))?;
    let bin = CoreProcess::binary().map_err(|error| error.to_string())?;
    let session = Shared::session().map_err(|failure| failure.message)?;
    let pane = Pane::from_env(&args.role);

    let mut server = Server::launch(&codex, &flags::base(&cwd, &bin, &[]), &cwd)?;
    let trusted = server.hooks(&cwd, &flags::hook_command(&bin))?;
    let opened = match &args.resume {
        Some(id) => {
            let opened = server.read_thread(id)?;
            CodexQueue::withdraw_with(&mut server, id)?;
            opened
        }
        None => server.start_thread(&cwd, &name(args, &session.project))?,
    };
    drop(server);
    if !opened.paginated {
        let warning = "this Codex session has an older history format: rexomp cannot show its model, tokens and todo";
        eprintln!("rexomp: warning: {warning}");
        mailbox::log(&session.dir, LOG, warning);
    }

    CodexHook::record_prompt(&session.dir, &opened.id, &prompt, args.resume.is_none());

    let full = session.config.codex_sandbox() == "danger-full-access";
    let config = session.config_home.join("rexomp");
    let access = if args.role == "sub" {
        let rights = sub_rights(&session, full)?;
        Access::of_sub(&rights, &cwd, &session.dir, &config, full)
    } else {
        Access::new(&args.role, &cwd, &session.dir, &config, full)
    };
    let mut command = Command::new(&codex);
    command.args(
        Tui {
            base: flags::base(&cwd, &bin, &trusted),
            access: &access,
            prompt: &prompt,
            model: args.model.as_deref(),
            effort: args.effort.as_deref(),
            thread: &opened.id,
            message: args.message.as_deref(),
            settings: &args.config,
        }
        .argv(),
    );
    command.env(LAUNCHED_ENV, &opened.id);
    if access != Access::Full {
        keep_core(session.dir.clone(), bin.clone());
    }
    let _relay = match access {
        // The relay's commands run outside the limits of a limited subagent.
        Access::Full | Access::Sub { .. } => None,
        Access::Workspace(_) | Access::ReadOnly(_) => {
            let relay = Relay::start(&session.dir, bin)
                .map_err(|error| format!("listening for the sandbox's commands: {error}"))?;
            command.env(RELAY_ENV, relay.socket());
            Some(relay)
        }
    };

    let log = |text: &str| mailbox::log(&session.dir, LOG, text);
    if let Some(pane) = &pane {
        pane.register(&session, &opened.id, &opened.rollout, log);
    }
    let queue = CodexQueue {
        codex: codex.clone(),
        cwd: cwd.clone(),
        thread: opened.id.clone(),
        dir: session.dir.clone(),
        opened: SystemTime::now(),
        threads: Threads::beside(&opened.rollout),
    };
    let first = CurrentSession {
        id: opened.id,
        transcript: opened.rollout,
    };
    let launched = first.id.clone();
    let switched = |old: &CurrentSession, new: &CurrentSession| {
        if let Some(pane) = &pane {
            pane.record_session(&session, new, log);
        }
        if new.id == old.id {
            return;
        }
        CodexHook::end_viewers(&session.dir, &old.id);
        // Ids sort by creation: an older session keeps the name it has, or its lack of one.
        if new.id > launched
            && let Err(error) = name_new(&codex, &cwd, &new.id, &name(args, &session.project))
        {
            log(&format!("naming session {}: {error}", new.id));
        }
    };
    let result = delivery::attend(&mut command, pane.as_ref(), first, queue, switched, log);
    if let Ok((_, last)) = &result {
        CodexHook::end_viewers(&session.dir, &last.id);
    }
    if let Some(pane) = &pane {
        pane.report_idle();
    }
    result
        .map(|(code, _)| ExitCode::from(u8::try_from(code).unwrap_or(1)))
        .map_err(|error| format!("cannot run Codex: {error}"))
}

/// A session the user opened in the TUI, unless Codex named it (a fork has its origin's name).
fn name_new(codex: &Path, cwd: &Path, id: &str, name: &str) -> Result<(), String> {
    let mut server = Server::launch(codex, &[], cwd)?;
    match server.read_thread(id)?.name {
        Some(_) => Ok(()),
        None => server.name_thread(id, name),
    }
}

/// From the subagent's own record; one without a record is read-only.
fn sub_rights(session: &Session, full: bool) -> Result<SubRights, String> {
    let id = std::env::var(SUB_ENV).unwrap_or_default();
    let state = session
        .ctx()
        .and_then(|ctx| ctx.state())
        .map_err(|failure| failure.message)?;
    Ok(state.subs.get(&id).map_or(SubRights::ReadOnly, |sub| {
        SubRights::of(&state, &sub.caller.block, sub.write, full)
    }))
}

/// What Codex's footer shows.
fn name(args: &Args, project: &str) -> String {
    let slug = std::env::var("REXOMP_SLUG").ok();
    match slug.filter(|slug| args.role == "rexomp_tab" && !slug.is_empty()) {
        Some(slug) => format!("rexompTab: {slug}"),
        None => format!("rexomp {}: {project}", args.role),
    }
}

/// The core a sandboxed command would start would be sandboxed too, so the runner does it.
fn keep_core(dir: StateDir, bin: PathBuf) {
    thread::spawn(move || {
        loop {
            let _ = CoreProcess::autostart(&dir, &bin, &SystemClock);
            thread::sleep(SWEEP);
        }
    });
}
