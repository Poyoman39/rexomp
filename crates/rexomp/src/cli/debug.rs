//! `rexomp-next debug …`: tools to watch the store work. Not a stable interface.

use std::process::ExitCode;

use clap::Subcommand;
use rexomp_client::core::{CoreProcess, Started};
use rexomp_domain::ops::Op;
use rexomp_store::clock::SystemClock;
use rexomp_store::intents::Intents;
use rexomp_store::overlay::Overlay;
use rexomp_store::paths::StateDir;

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
    let dir = match Shared::state_dir() {
        Ok(dir) => dir,
        Err(error) => return Shared::fail(error),
    };
    let DebugCommand::Note { command } = args.command;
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
    let core = if !autostart {
        match CoreProcess::running(dir) {
            Some(pid) => format!("core running, pid {pid}"),
            None => "core not running, not started".to_owned(),
        }
    } else {
        // The intent is already durable: a failed start is only a warning.
        let started = CoreProcess::binary()
            .map_err(|error| error.to_string())
            .and_then(|exe| {
                CoreProcess::autostart(dir, &exe, &SystemClock).map_err(|error| error.to_string())
            });
        match started {
            Ok(Started::AlreadyRunning(pid)) => format!("core running, pid {pid}"),
            Ok(Started::Spawned(pid)) => format!("core starting, pid {pid}"),
            Ok(Started::Throttled) => "core not running, start throttled".to_owned(),
            Err(error) => format!("core not started: {error}"),
        }
    };
    println!("queued {} {} ({core})", intent.id, intent.op.name());
    ExitCode::SUCCESS
}

fn list(dir: &StateDir) -> ExitCode {
    let snapshot = match Overlay::read(dir) {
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
        println!(
            "{} pending intents need a newer rexomp-next",
            snapshot.unknown
        );
    }
    ExitCode::SUCCESS
}
