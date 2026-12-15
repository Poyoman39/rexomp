//! `rexomp import rexomp09` (§12.6).

use std::process::ExitCode;

use clap::Subcommand;
use rexomp_git::{GitCli, GitDeadlines};
use rexomp_memory::Kit;
use rexomp_store::clock::SystemClock;
use rexomp_store::import::{ImportReport, Outcome, Rexomp09Import};
use rexomp_store::paths::{Project, StateDir};

use super::shared::Shared;

/// Bring state from another tool into this project. The source is only read.
#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: ImportCommand,
}

#[derive(Subcommand)]
enum ImportCommand {
    /// Import the worktrees rexomp 0.x tagged (`git config branch.<b>.rexomp-*`) as active
    /// rexompTabs, their description as the brief. Safe to run again.
    Rexomp09 {
        /// Print the plan without writing anything.
        #[arg(long)]
        dry_run: bool,
    },
}

pub fn run(args: Args) -> ExitCode {
    let dir = match Shared::state_dir() {
        Ok(dir) => dir,
        Err(error) => return Shared::fail(error),
    };
    match args.command {
        ImportCommand::Rexomp09 { dry_run } => rexomp09(&dir, dry_run),
    }
}

fn rexomp09(dir: &StateDir, dry_run: bool) -> ExitCode {
    let Some(root) = std::env::current_dir()
        .ok()
        .and_then(|cwd| Project::root(&cwd))
    else {
        return Shared::fail("not inside a git repository");
    };
    let timeouts = Shared::timeouts();
    let git = GitCli::new(GitDeadlines {
        local: timeouts.git,
        worktree: timeouts.git_worktree,
        fetch_interactive: timeouts.fetch_interactive,
        fetch_background: timeouts.fetch_background,
        review_status: timeouts.review_status,
    });
    let client = Shared::client();
    let report = match Rexomp09Import::run(dir, &root, &git, &Kit, &SystemClock, &client, dry_run) {
        Ok(report) => report,
        Err(error) => return Shared::fail(error),
    };
    let mode = if dry_run {
        " (dry run: nothing written)"
    } else {
        ""
    };
    println!(
        "rexomp 0.x worktrees of {} → {}{mode}",
        root.display(),
        dir.path().display()
    );
    let new = print_items(&report, dry_run);
    println!("git config is only read: the 0.x keys stay for rexomp 0.x");
    if !dry_run && new > 0 {
        eprintln!("({})", Shared::nudge_core(dir, true));
    }
    ExitCode::SUCCESS
}

/// Prints one line per item and the totals; returns how many are new.
fn print_items(report: &ImportReport, dry_run: bool) -> usize {
    let (mut new, mut present, mut skipped) = (0, 0, 0);
    for item in &report.items {
        let (label, reason) = match &item.outcome {
            Outcome::Queued => ("queued ", String::new()),
            Outcome::Planned => ("import ", String::new()),
            Outcome::Present => ("present", String::new()),
            Outcome::Skipped(reason) => ("skipped", format!(": {reason}")),
        };
        match item.outcome {
            Outcome::Queued | Outcome::Planned => new += 1,
            Outcome::Present => present += 1,
            Outcome::Skipped(_) => skipped += 1,
        }
        println!("  {label}  {} → {}{reason}", item.source, item.target);
    }
    let verb = if dry_run { "to import" } else { "queued" };
    println!("{new} {verb}, {present} already present, {skipped} skipped");
    new
}
