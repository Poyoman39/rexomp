//! `rexomp-next memory …` (§6.5): the only way agents write the memory tree.

use std::io::{IsTerminal, Read};
use std::process::ExitCode;

use clap::Subcommand;
use rexomp_client::memory::{MemoryClient, MemoryError, PutOutcome};
use rexomp_store::clock::SystemClock;
use rexomp_store::paths::StateDir;

use super::shared::Shared;

const REFUSED: u8 = 2;

/// The project's memory: decisions, knowledge, requirements, open questions, summaries, briefs.
#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: MemoryCommand,
}

#[derive(Subcommand)]
enum MemoryCommand {
    /// List every file with its rev; pending writes and generated files are marked.
    Ls,
    /// Print a file after a `rev: <rev>` line. Pass that rev as `--base` to put or rm.
    Get {
        path: String,
        /// An older version, from `memory log`.
        #[arg(long)]
        rev: Option<String>,
    },
    /// Write a file from stdin. A stale base is merged; a conflict exits 2 with markers.
    Put {
        path: String,
        /// The rev the new content was based on; `none` for a new file.
        #[arg(long)]
        base: String,
        #[arg(long, hide = true)]
        no_autostart: bool,
    },
    /// Remove a file; refused (exit 2) when it changed since `--base`.
    Rm {
        path: String,
        #[arg(long)]
        base: String,
        #[arg(long, hide = true)]
        no_autostart: bool,
    },
    /// Rename a file.
    Mv {
        from: String,
        to: String,
        #[arg(long, hide = true)]
        no_autostart: bool,
    },
    /// List a file's versions, newest first.
    Log { path: String },
    /// Print the memory directory.
    Path,
}

pub fn run(args: Args) -> ExitCode {
    let dir = match Shared::state_dir() {
        Ok(dir) => dir,
        Err(error) => return Shared::fail(error),
    };
    let result = match args.command {
        MemoryCommand::Ls => ls(&dir),
        MemoryCommand::Get { path, rev } => get(&dir, &path, rev.as_deref()),
        MemoryCommand::Put {
            path,
            base,
            no_autostart,
        } => put(&dir, &path, &base, !no_autostart),
        MemoryCommand::Rm {
            path,
            base,
            no_autostart,
        } => MemoryClient::rm(&dir, &SystemClock, Shared::client(), &path, &base)
            .map(|_| queued(&dir, !no_autostart, &format!("removal of {path}"))),
        MemoryCommand::Mv {
            from,
            to,
            no_autostart,
        } => MemoryClient::mv(&dir, &SystemClock, Shared::client(), &from, &to)
            .map(|_| queued(&dir, !no_autostart, &format!("move of {from} to {to}"))),
        MemoryCommand::Log { path } => log(&dir, &path),
        MemoryCommand::Path => {
            println!("{}", dir.memory().display());
            Ok(ExitCode::SUCCESS)
        }
    };
    match result {
        Ok(code) => code,
        Err(error @ MemoryError::Stale { .. }) => {
            eprintln!("rexomp-next: {error}");
            ExitCode::from(REFUSED)
        }
        Err(error) => Shared::fail(error),
    }
}

fn queued(dir: &StateDir, autostart: bool, what: &str) -> ExitCode {
    let core = Shared::nudge_core(dir, autostart);
    eprintln!("queued {what} ({core})");
    ExitCode::SUCCESS
}

fn ls(dir: &StateDir) -> Result<ExitCode, MemoryError> {
    for entry in MemoryClient::ls(dir)? {
        let mark = match (entry.pending, entry.generated) {
            (true, _) => "  (pending)",
            (_, true) => "  (generated)",
            _ => "",
        };
        println!("{}  {:>6}  {}{mark}", entry.rev, entry.chars, entry.path);
    }
    Ok(ExitCode::SUCCESS)
}

fn get(dir: &StateDir, path: &str, rev: Option<&str>) -> Result<ExitCode, MemoryError> {
    let (rev, content) = MemoryClient::get(dir, path, rev)?;
    print!("rev: {rev}\n{content}");
    Ok(ExitCode::SUCCESS)
}

fn put(dir: &StateDir, path: &str, base: &str, autostart: bool) -> Result<ExitCode, MemoryError> {
    let mut stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Err(MemoryError::Invalid(
            "pipe the new content on stdin".to_owned(),
        ));
    }
    let mut content = String::new();
    stdin
        .read_to_string(&mut content)
        .map_err(|error| MemoryError::Invalid(format!("reading stdin: {error}")))?;
    match MemoryClient::put(dir, &SystemClock, Shared::client(), path, base, &content)? {
        PutOutcome::Unchanged { rev } => {
            println!("rev: {rev}");
            eprintln!("unchanged");
        }
        PutOutcome::Queued {
            rev,
            merged,
            warnings,
            ..
        } => {
            if merged {
                println!("merged with concurrent change");
            }
            println!("rev: {rev}");
            for warning in warnings {
                eprintln!("rexomp-next: warning: {path}: {warning}");
            }
            let core = Shared::nudge_core(dir, autostart);
            eprintln!("queued ({core})");
        }
        PutOutcome::Conflict { markers, current } => {
            print!("{markers}");
            eprintln!(
                "rexomp-next: {path} changed since rev {base} and the changes conflict; resolve \
                 the markers above and put again with --base {current}"
            );
            return Ok(ExitCode::from(REFUSED));
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn log(dir: &StateDir, path: &str) -> Result<ExitCode, MemoryError> {
    for entry in MemoryClient::log(dir, path)? {
        let when = entry.stamp.as_deref().unwrap_or("");
        println!("{}  {:<19}  {}", entry.rev, when, entry.label);
    }
    Ok(ExitCode::SUCCESS)
}
