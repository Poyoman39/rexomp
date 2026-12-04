//! `rexomp term|view|pane` (§15) and the pane processes they start (`_pane`, `_term-run`,
//! `_layout`), hidden from help.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use clap::{Subcommand, ValueEnum};
use rexomp_client::layout::{How, LayoutExec};
use rexomp_client::lifecycle::init::PtyRun;
use rexomp_client::lifecycle::{Ctx, Failure};
use rexomp_client::pane::{Host, PaneFiles, PaneSpec};
use rexomp_client::term::{Term, TermDir, TermMeta};
use rexomp_client::view::View;
use rexomp_domain::state::PaneKind;
use rexomp_pty::{Ending, Pty, Spec};

use super::lifecycle::Session;
use super::shared::Shared;

#[derive(Subcommand)]
pub enum PaneCommand {
    /// Run a shell command in a service pane beside this agent and mirror its output; exits
    /// with its code, 129 when the pane closed, 143 when stopped. omp's named jobs run here.
    Term {
        #[arg(long)]
        label: String,
        /// One shell command line (several words are joined with spaces).
        #[arg(last = true, required = true)]
        cmd: Vec<String>,
    },
    /// Stream a subagent's transcript; with --done-key, end once that key is marked done.
    View {
        transcript: PathBuf,
        #[arg(long)]
        done_key: Option<String>,
    },
    /// Child panes beside this agent.
    Pane {
        #[command(subcommand)]
        command: PaneAction,
    },
    #[command(name = "_pane", hide = true)]
    Host { pane_id: String },
    #[command(name = "_term-run", hide = true)]
    TermRun { dir: PathBuf },
    #[command(name = "_layout", hide = true)]
    Layout {
        #[command(subcommand)]
        command: LayoutAction,
    },
}

#[derive(Subcommand)]
pub enum PaneAction {
    /// Open a pane beside this agent (`REXOMP_ANCHOR_BLOCK`, else `REX_BLOCK`) and print its
    /// block. A service runs on the pty runner; an agent pane is reused within 12 s of its end.
    Open {
        #[arg(long, value_enum)]
        kind: Kind,
        #[arg(long)]
        label: String,
        /// Reclaims the same pane on rerun (a subagent's session id).
        #[arg(long)]
        key: Option<String>,
        #[arg(last = true, required = true)]
        cmd: Vec<String>,
    },
    /// Mark the view of `key` done: it prints its closing line and its pane closes in 15 s.
    Done {
        key: String,
    },
    Stop {
        dir: PathBuf,
    },
    Restart {
        dir: PathBuf,
    },
}

#[derive(Subcommand)]
pub enum LayoutAction {
    /// Equalize the columns beside `anchor`.
    Equalize {
        anchor: String,
        #[arg(long, default_value_t = 0)]
        delay_ms: u64,
    },
    /// Print what opening each kind would do beside `anchor` (default `REX_BLOCK`), and the
    /// pending resizes.
    Plan { anchor: Option<String> },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum Kind {
    Agent,
    Ask,
    Onboarding,
    Service,
    Init,
    Band,
}

impl From<Kind> for PaneKind {
    fn from(kind: Kind) -> PaneKind {
        match kind {
            Kind::Agent => PaneKind::Agent,
            Kind::Ask => PaneKind::Ask,
            Kind::Onboarding => PaneKind::Onboarding,
            Kind::Service => PaneKind::Service,
            Kind::Init => PaneKind::Init,
            Kind::Band => PaneKind::Band,
        }
    }
}

/// The pty runner behind the client's init port.
pub struct PtyPort;

impl PtyRun for PtyPort {
    fn run(
        &self,
        argv: &[String],
        cwd: &Path,
        env: &[(String, String)],
        log: &Path,
        started: &mut dyn FnMut(u32),
    ) -> io::Result<(i32, bool)> {
        let spec = Spec {
            argv,
            cwd,
            env,
            log,
            owner: None,
            watch: None,
            interactive: true,
        };
        let outcome = Pty::run(&spec, started)?;
        Ok((outcome.code, outcome.ending == Ending::PaneClosed))
    }
}

pub fn run(command: PaneCommand) -> ExitCode {
    if let PaneCommand::View {
        transcript,
        done_key,
    } = &command
    {
        return view(transcript, done_key.as_deref());
    }
    let session = match Session::open() {
        Ok(session) => session,
        Err(error) => return Shared::fail(error.message),
    };
    let ctx = match session.ctx() {
        Ok(ctx) => ctx,
        Err(error) => return Shared::fail(error.message),
    };
    let result = match command {
        PaneCommand::Term { label, cmd } => term(&ctx, &label, &cmd.join(" ")),
        PaneCommand::View { .. } => Ok(ExitCode::SUCCESS),
        PaneCommand::Pane { command } => pane(&ctx, command),
        PaneCommand::Host { pane_id } => Host::run(&ctx, &pane_id).map(|()| ExitCode::SUCCESS),
        PaneCommand::TermRun { dir } => term_run(&dir),
        PaneCommand::Layout { command } => layout(&ctx, command),
    };
    result.unwrap_or_else(|error| {
        eprintln!("rexomp: {}", error.message);
        ExitCode::from(error.code)
    })
}

pub fn pane(ctx: &Ctx<'_>, action: PaneAction) -> Result<ExitCode, Failure> {
    match action {
        PaneAction::Open {
            kind,
            label,
            key,
            cmd,
        } => {
            let anchor = anchor()?;
            let block = match kind {
                Kind::Service => {
                    let term = new_term(ctx, &label, &Shared::quote_line(&cmd), None)?;
                    Term::open(ctx, &term, &anchor)?
                }
                _ => {
                    let spec = PaneSpec {
                        anchor,
                        kind: kind.into(),
                        label,
                        key,
                        rows: None,
                        argv: cmd,
                        cwd: cwd(),
                    };
                    let opened = LayoutExec::open(ctx, &spec)?;
                    if opened.how != How::Opened {
                        eprintln!("{:?} {}", opened.how, opened.pane_id);
                    }
                    opened.block
                }
            };
            println!("{block}");
            Ok(ExitCode::SUCCESS)
        }
        PaneAction::Done { key } => {
            PaneFiles::mark_done(ctx.dir, &key).map_err(|e| Failure::new(1, e.to_string()))?;
            Ok(ExitCode::SUCCESS)
        }
        PaneAction::Stop { dir } => {
            Term::stop(ctx, &TermDir::open(&dir), || Ok(()))
                .map_err(|e| Failure::new(1, format!("{}: {e}", dir.display())))?;
            Ok(ExitCode::SUCCESS)
        }
        PaneAction::Restart { dir } => {
            let anchor = anchor()?;
            let old = TermDir::open(&dir);
            let meta = old
                .meta()
                .map_err(|e| Failure::new(1, format!("{}: {e}", dir.display())))?;
            Term::stop(ctx, &old, || Ok(()))
                .map_err(|e| Failure::new(1, format!("{}: {e}", dir.display())))?;
            let fresh = TermMeta {
                label: meta.label,
                cmd: meta.cmd,
                cwd: meta.cwd,
                slug: meta.slug,
                ..TermMeta::default()
            };
            let term = create_term(ctx, &fresh)?;
            Term::open(ctx, &term, &anchor)?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

pub fn layout(ctx: &Ctx<'_>, action: LayoutAction) -> Result<ExitCode, Failure> {
    match action {
        LayoutAction::Equalize { anchor, delay_ms } => {
            std::thread::sleep(Duration::from_millis(delay_ms));
            LayoutExec::equalize(ctx, &anchor)?;
        }
        LayoutAction::Plan { anchor } => {
            let anchor = match anchor {
                Some(anchor) => anchor,
                None => var("REX_BLOCK").ok_or_else(|| Failure::new(1, "no REX_BLOCK"))?,
            };
            for (what, ops) in LayoutExec::plan(ctx, &anchor)? {
                if ops.is_empty() {
                    println!("{what}: nothing");
                }
                for op in ops {
                    println!("{what}: {op:?}");
                }
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// `term`: the omp job side (§15.3). Without a pane (no Rex block, Rex down), the command runs
/// here instead, so the job still works (P1).
fn term(ctx: &Ctx<'_>, label: &str, cmd: &str) -> Result<ExitCode, Failure> {
    let stop = Arc::new(AtomicBool::new(false));
    for signal in [
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGHUP,
    ] {
        signal_hook::flag::register(signal, Arc::clone(&stop))
            .map_err(|e| Failure::new(1, format!("signals: {e}")))?;
    }
    let term = new_term(ctx, label, cmd, Some(std::process::id()))?;
    let opened = anchor().and_then(|anchor| Term::open(ctx, &term, &anchor));
    if let Err(error) = opened {
        eprintln!("rexomp: no service pane ({}); running here", error.message);
        let _ = std::fs::remove_dir_all(term.path());
        let shell = var("SHELL").unwrap_or_else(|| "/bin/sh".to_owned());
        let status = Command::new(shell)
            .arg("-c")
            .arg(cmd)
            .status()
            .map_err(|e| Failure::new(1, e.to_string()))?;
        return Ok(exit(rexomp_pty::Outcome::code(status)));
    }
    let code = Term::follow(ctx, &term, &stop, &mut io::stdout())
        .map_err(|e| Failure::new(1, format!("{}: {e}", term.path().display())))?;
    Ok(exit(code))
}

fn new_term(ctx: &Ctx<'_>, label: &str, cmd: &str, owner: Option<u32>) -> Result<TermDir, Failure> {
    let meta = TermMeta {
        label: label.to_owned(),
        cmd: cmd.to_owned(),
        cwd: cwd(),
        owner_pid: owner,
        slug: ctx.env.slug.clone(),
        ..TermMeta::default()
    };
    create_term(ctx, &meta)
}

fn create_term(ctx: &Ctx<'_>, meta: &TermMeta) -> Result<TermDir, Failure> {
    TermDir::create(ctx.dir, meta, ctx.now()).map_err(|e| Failure::new(1, format!("terms: {e}")))
}

/// `_term-run <dir>`: the service pane's runner. Exits with the service's code, 129 or 143.
fn term_run(dir: &Path) -> Result<ExitCode, Failure> {
    let term = TermDir::open(dir);
    let meta = term
        .meta()
        .map_err(|e| Failure::new(1, format!("{}: {e}", dir.display())))?;
    let _ = term.update(|meta| meta.runner_pid = Some(std::process::id()));
    println!("\x1b[1m$ {}\x1b[0m", meta.cmd);
    let shell = var("SHELL").unwrap_or_else(|| "/bin/sh".to_owned());
    let argv = [shell, "-c".to_owned(), meta.cmd.clone()];
    let log = term.log();
    let spec = Spec {
        argv: &argv,
        cwd: &meta.cwd,
        env: &[],
        log: &log,
        owner: meta.owner_pid,
        watch: Some(dir),
        interactive: true,
    };
    let outcome = Pty::run(&spec, |pgid| {
        let _ = term.update(|meta| meta.child_pgid = Some(pgid));
    })
    .map_err(|e| Failure::new(1, format!("pty: {e}")))?;
    if term.exists() {
        let _ = rexomp_pty::write_exit(&term.exit_path(), outcome.code);
    }
    Ok(exit(outcome.code))
}

fn view(transcript: &Path, done_key: Option<&str>) -> ExitCode {
    let dir = Shared::state_dir().ok();
    let done = || match (&dir, done_key) {
        (Some(dir), Some(key)) => PaneFiles::done(dir, key),
        _ => false,
    };
    match View::follow(transcript, &done, &mut io::stdout()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => Shared::fail(error),
    }
}

fn anchor() -> Result<String, Failure> {
    var("REXOMP_ANCHOR_BLOCK")
        .or_else(|| var("REX_BLOCK"))
        .ok_or_else(|| Failure::new(1, "run this inside a Rex pane (no REX_BLOCK)"))
}

fn var(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|value| !value.is_empty())
}

fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
}

fn exit(code: i32) -> ExitCode {
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
