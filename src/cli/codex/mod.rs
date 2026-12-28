//! `rexomp _codex`: creates or finds the Codex session, opens it in Codex's own TUI on this
//! terminal and, while it runs, delivers the pane's inbox and runs the commands the sandbox
//! cannot (§14.7).

mod delivery;
mod flags;
pub mod relay;
mod server;

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rexomp_agent::codex::Codex;
use rexomp_client::core::{CoreProcess, RELAY_ENV};
use rexomp_client::rpc::CoreLink;
use rexomp_core::session::Session;
use rexomp_exec::Process;
use rexomp_proto::rpc::{AgentReport, MasterRegister, method};
use rexomp_store::clock::SystemClock;
use rexomp_store::paths::StateDir;
use serde::Serialize;
use signal_hook::consts::{SIGHUP, SIGINT, SIGKILL, SIGQUIT, SIGTERM};
use signal_hook::iterator::Signals;

use self::delivery::{CodexQueue, Delivery, Event};
use self::flags::{Access, Tui};
use self::relay::Relay;
use self::server::{Server, Thread};
use super::codex_hook::CodexHook;
use super::mailbox::{Pane, SWEEP};
use super::master::MasterCli;
use super::shared::Shared;

/// How long Codex has to leave once its pane closes.
const LEAVE: Duration = Duration::from_secs(5);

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
}

pub fn run(args: Args) -> ExitCode {
    start(&args).unwrap_or_else(Shared::fail)
}

fn start(args: &Args) -> Result<ExitCode, String> {
    let codex = Codex::binary().ok_or(
        "Codex is not installed: no `codex` on PATH nor in the ChatGPT app (agent.kind is codex)",
    )?;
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
        log(&session.dir, warning);
    }

    CodexHook::record_prompt(&session.dir, &opened.id, &prompt, args.resume.is_none());

    let full = session.config.codex_sandbox() == "danger-full-access";
    let access = Access::new(
        &args.role,
        &cwd,
        &session.dir,
        &session.config_home.join("rexomp"),
        full,
    );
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
        }
        .argv(),
    );
    let _relay = if full {
        None
    } else {
        keep_core(session.dir.clone(), bin.clone());
        let relay = Relay::start(&session.dir, bin)
            .map_err(|error| format!("listening for the sandbox's commands: {error}"))?;
        command.env(RELAY_ENV, relay.socket());
        Some(relay)
    };

    if let Some(pane) = &pane {
        register(&session, pane, &opened);
    }
    let queue = CodexQueue {
        codex,
        cwd,
        thread: opened.id.clone(),
    };
    let result = attend(&mut command, pane.as_ref(), &session, opened.rollout, queue);
    CodexHook::end_viewers(&session.dir, &opened.id);
    if let Some(pane) = &pane {
        report_idle(pane);
    }
    result
        .map(|code| ExitCode::from(u8::try_from(code).unwrap_or(1)))
        .map_err(|error| format!("cannot run Codex: {error}"))
}

/// What Codex's footer shows.
fn name(args: &Args, project: &str) -> String {
    let slug = std::env::var("REXOMP_SLUG").ok();
    match slug.filter(|slug| args.role == "rexomp_tab" && !slug.is_empty()) {
        Some(slug) => format!("rexompTab: {slug}"),
        None => format!("rexomp {}: {project}", args.role),
    }
}

/// Codex on this terminal until it exits, with its inbox delivered meanwhile.
fn attend(
    command: &mut Command,
    pane: Option<&Pane>,
    session: &Session,
    rollout: PathBuf,
    queue: CodexQueue,
) -> std::io::Result<i32> {
    let delivery = pane.and_then(Pane::mailbox).map(|mailbox| Delivery {
        mailbox,
        rollout,
        queue,
    });
    if let Some(delivery) = &delivery {
        let on_open = std::env::var("REXOMP_INBOX_ON_OPEN").unwrap_or_default();
        delivery.open(on_open != "deliver");
    }
    // Handled, not ignored: Codex would inherit an ignored signal.
    let mut signals = Signals::new([SIGINT, SIGQUIT, SIGHUP, SIGTERM])?;
    let mut child = command.spawn()?;
    let pid = child.id();
    thread::spawn(move || {
        for signal in signals.forever() {
            if signal == SIGHUP || signal == SIGTERM {
                let _ = Process::signal(pid, signal);
                thread::sleep(LEAVE);
                let _ = Process::signal(pid, SIGKILL);
            }
        }
    });
    let (events, received) = mpsc::channel();
    let _watch = delivery
        .as_ref()
        .and_then(|delivery| delivery.watch(events.clone()));
    let status = thread::scope(|scope| {
        if let (Some(delivery), Some(pane)) = (&delivery, pane) {
            let wake = events.clone();
            delivery
                .mailbox
                .listen(pane.hello(), move || wake.send(Event::Wake).is_ok());
            let _ = events.send(Event::Wake);
            scope.spawn(move || delivery.run(&received, |error| log(&session.dir, error)));
        }
        let status = child.wait();
        let _ = events.send(Event::Stop);
        status
    })?;
    if let Some(Err(error)) = delivery.as_ref().map(Delivery::close) {
        log(&session.dir, &error);
    }
    Ok(rexomp_exec::exit_code(status))
}

/// The session file, as an extension reports it: to the core, or recorded when it is down.
fn register(session: &Session, pane: &Pane, opened: &Thread) {
    let file = Some(opened.rollout.display().to_string());
    match pane.role.as_str() {
        "master" => record(
            session,
            pane,
            method::MASTER_REGISTER,
            &MasterRegister {
                id: pane.block.clone(),
                block: pane.block.clone(),
                pid: std::process::id(),
                session_file: file,
            },
        ),
        "rexomp_tab" => record(
            session,
            pane,
            method::AGENT_REPORT,
            &AgentReport {
                transcript: file,
                ..pane.report()
            },
        ),
        _ => {}
    }
    report_idle(pane);
}

fn record(session: &Session, pane: &Pane, method: &str, params: &impl Serialize) {
    if notify(pane, method, params) {
        return;
    }
    let recorded = serde_json::to_string(params)
        .map_err(|error| error.to_string())
        .and_then(|params| {
            let ctx = session.ctx().map_err(|failure| failure.message)?;
            MasterCli::ext(&ctx, method, &params).map_err(|failure| failure.message)
        });
    if let Err(error) = recorded {
        log(&session.dir, &format!("{method}: {error}"));
    }
}

fn report_idle(pane: &Pane) {
    let idle = AgentReport {
        state: Some("idle".to_owned()),
        activity: Some(String::new()),
        ..pane.report()
    };
    notify(pane, method::AGENT_REPORT, &idle);
}

fn notify(pane: &Pane, method: &str, params: &impl Serialize) -> bool {
    CoreLink::connect(&pane.dir, pane.hello()).is_some_and(|mut link| link.notify(method, params))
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

/// Codex's TUI owns the terminal: problems go to `logs/codex.log`.
fn log(dir: &StateDir, text: &str) {
    if let Ok(mut file) = rexomp_exec::open_capped_log(&dir.logs().join("codex.log")) {
        let _ = writeln!(file, "{}: {text}", std::process::id());
    }
}
