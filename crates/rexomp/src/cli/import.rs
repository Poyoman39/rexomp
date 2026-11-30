//! `rexomp-next import eclips` (§6.6, §12.6).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Subcommand;
use rexomp_memory::Kit;
use rexomp_store::clock::SystemClock;
use rexomp_store::import::{EclipsImport, Outcome};
use rexomp_store::paths::Project;

use super::shared::Shared;

/// Bring state from another tool into this project. The source is only read.
#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: ImportCommand,
}

#[derive(Subcommand)]
enum ImportCommand {
    /// Import an eclips project: summaries, briefs, memory.md, workers and the master record.
    /// Safe to run again: nothing is imported twice.
    Eclips {
        /// eclips project name, or the path of its state dir. Default: this repo's name.
        #[arg(long)]
        project: Option<String>,
        /// Print the plan without writing anything.
        #[arg(long)]
        dry_run: bool,
    },
}

pub fn run(args: Args) -> ExitCode {
    let ImportCommand::Eclips { project, dry_run } = args.command;
    let dir = match Shared::state_dir() {
        Ok(dir) => dir,
        Err(error) => return Shared::fail(error),
    };
    let Some(source) = source(project) else {
        return Shared::fail("cannot tell the eclips project: pass --project <name|path>");
    };
    let report = match EclipsImport::run(
        &dir,
        &source,
        &Kit,
        &SystemClock,
        &Shared::client(),
        dry_run,
    ) {
        Ok(report) => report,
        Err(error) => return Shared::fail(error),
    };

    let mode = if dry_run {
        " (dry run: nothing written)"
    } else {
        ""
    };
    println!(
        "eclips {} → {}{mode}",
        source.display(),
        dir.path().display()
    );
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
    if let Some(proposal) = &report.proposal {
        println!("inbox: posted a proposal to the masters: {proposal}");
    }
    println!("model roles, if you use them, to rename in your omp config (nothing was changed):");
    for (from, to) in EclipsImport::ROLES {
        println!("  {from} → {to}");
    }
    let config = std::env::home_dir().map(|home| home.join(".config/eclips/config"));
    if let Some(snippet) = config.and_then(|path| EclipsImport::config_snippet(&path)) {
        println!(
            "eclips user settings, to paste into ~/.config/rexomp/config.toml if you want them:"
        );
        print!("{snippet}");
    }
    println!(
        "not imported: panes, asks, inits, terms, views, prompts, handoff, dashboard (rebuilt by \
         rexomp); project scripts come with the scripts plugin"
    );
    if !dry_run && new > 0 {
        eprintln!("({})", Shared::nudge_core(&dir, true));
    }
    ExitCode::SUCCESS
}

/// `--project` as a path (contains `/`) or a name; default: this repo's directory name.
fn source(project: Option<String>) -> Option<PathBuf> {
    if let Some(path) = project.as_deref().filter(|p| p.contains('/')) {
        return Some(PathBuf::from(path));
    }
    let name = match project {
        Some(name) => name,
        None => Project::discover(&std::env::current_dir().ok()?)?.name,
    };
    let xdg = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
    EclipsImport::source(&name, xdg, std::env::home_dir())
}
