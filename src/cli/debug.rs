//! `rexomp debug …`: tools to watch the store work. Not a stable interface.

use std::process::ExitCode;

use clap::Subcommand;
use rexomp_domain::ops::Op;
use rexomp_memory::Kit;
use rexomp_store::clock::SystemClock;
use rexomp_store::intents::Intents;
use rexomp_store::overlay::Overlay;
use rexomp_store::paths::StateDir;

use super::inbox::{InboxCommand, InboxDebug};
use super::lifecycle::Session;
use super::panes::{LayoutAction, PaneAction};
use super::probe::{GhCommand, GitCommand, Probe, RexCommand};
use super::shared::Shared;

/// [debug] Development tools, not a stable interface.
#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: DebugCommand,
}

#[derive(Subcommand)]
enum DebugCommand {
    /// [debug] Keyed notes written through intents, to watch queueing and applying.
    Note {
        #[command(subcommand)]
        command: NoteCommand,
    },
    /// [debug] Read-only git calls through the git port.
    Git {
        #[command(subcommand)]
        command: GitCommand,
    },
    /// [debug] Read-only gh calls through the gh port.
    Gh {
        #[command(subcommand)]
        command: GhCommand,
    },
    /// [debug] Read-only Rex calls through the Rex port.
    Rex {
        #[command(subcommand)]
        command: RexCommand,
    },
    /// [debug] Post pings and deliver them like a master's extension.
    Inbox {
        #[command(subcommand)]
        command: InboxCommand,
    },
    /// [debug] The layout planner on the current tab.
    Layout {
        #[command(subcommand)]
        command: LayoutDebug,
    },
    /// [debug] Open child panes through the layout engine, or mark a view done.
    Pane {
        #[command(subcommand)]
        command: PaneAction,
    },
    /// [debug] Open a scratch tab to try how screensavers coordinate across panes.
    #[command(hide = true)]
    ScreensaverDemo {
        #[arg(long, hide = true)]
        pane: Option<String>,
        #[arg(long, hide = true)]
        dir: Option<std::path::PathBuf>,
    },
}

#[derive(Subcommand)]
enum LayoutDebug {
    /// Print what opening each kind would do beside `anchor` (default `REX_BLOCK`).
    Plan { anchor: Option<String> },
}

#[derive(Subcommand)]
enum NoteCommand {
    /// Queue a note (an intent); the core applies it.
    Set {
        key: String,
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        /// Do not start the core if it is down, so the intent stays pending.
        #[arg(long)]
        no_autostart: bool,
    },
    /// Queue a note's removal; removing a missing note is rejected by the core.
    Rm {
        key: String,
        /// Do not start the core if it is down, so the intent stays pending.
        #[arg(long)]
        no_autostart: bool,
    },
    /// List notes as clients see them: applied state plus pending intents.
    Ls,
}

pub fn run(args: Args) -> ExitCode {
    let command = match args.command {
        DebugCommand::Note { command } => command,
        DebugCommand::Git { command } => return Probe::git(command),
        DebugCommand::Gh { command } => return Probe::gh(command),
        DebugCommand::Rex { command } => return Probe::rex(command),
        DebugCommand::Inbox { command } => return InboxDebug::run(command),
        DebugCommand::Layout {
            command: LayoutDebug::Plan { anchor },
        } => return with_ctx(|ctx| super::panes::layout(ctx, LayoutAction::Plan { anchor })),
        DebugCommand::Pane { command } => {
            return with_ctx(|ctx| super::panes::pane(ctx, command));
        }
        DebugCommand::ScreensaverDemo { pane, dir } => {
            return super::screensaver_demo::run(pane, dir);
        }
    };
    let dir = match Shared::state_dir() {
        Ok(dir) => dir,
        Err(error) => return Shared::fail(error),
    };
    match command {
        NoteCommand::Set {
            key,
            text,
            no_autostart,
        } => queue(
            &dir,
            Op::DebugNoteSet {
                key,
                text: text.join(" "),
            },
            !no_autostart,
        ),
        NoteCommand::Rm { key, no_autostart } => {
            queue(&dir, Op::DebugNoteRemoved { key }, !no_autostart)
        }
        NoteCommand::Ls => list(&dir),
    }
}

fn queue(dir: &StateDir, op: Op, autostart: bool) -> ExitCode {
    let intent = match Intents::append(dir, &SystemClock, Shared::client(), op) {
        Ok(intent) => intent,
        Err(error) => return Shared::fail(error),
    };
    let core = Shared::nudge_core(dir, autostart);
    println!("queued {} {} ({core})", intent.id, intent.op.name());
    ExitCode::SUCCESS
}

fn list(dir: &StateDir) -> ExitCode {
    let snapshot = match Overlay::read(dir, &Kit) {
        Ok(snapshot) => snapshot,
        Err(error) => return Shared::fail(error),
    };
    for (key, text) in &snapshot.state.debug_notes {
        let pending = snapshot.committed.debug_notes.get(key) != Some(text);
        let mark = if pending { "  (pending)" } else { "" };
        println!("{key} = {text}{mark}");
    }
    for key in snapshot.committed.debug_notes.keys() {
        if !snapshot.state.debug_notes.contains_key(key) {
            println!("{key}  (pending removal)");
        }
    }
    if snapshot.unknown > 0 {
        println!("{} pending intents need a newer rexomp", snapshot.unknown);
    }
    ExitCode::SUCCESS
}

fn with_ctx(
    run: impl FnOnce(
        &rexomp_client::lifecycle::Ctx<'_>,
    ) -> Result<ExitCode, rexomp_client::lifecycle::Failure>,
) -> ExitCode {
    let result = Session::open().and_then(|session| run(&session.ctx()?));
    result.unwrap_or_else(|error| {
        eprintln!("rexomp: {}", error.message);
        ExitCode::from(error.code)
    })
}
