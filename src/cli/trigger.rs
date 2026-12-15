use std::path::Path;
use std::process::ExitCode;

use clap::Subcommand;
use rexomp_config::triggers::{Layer, TriggerFiles};
use rexomp_core::scheduler::TriggerSetup;
use rexomp_memory::Kit;
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::overlay::Overlay;
use rexomp_store::paths::StateDir;
use rexomp_store::triggers::{FiredEvent, TriggerRecord};
use serde::Serialize;

use super::shared::Shared;
use rexomp_core::session::Session;

#[derive(clap::Args)]
#[command(
    about = "Triggers: built-in event sources that notify the master or start an agent on each event (~/.config/rexomp/triggers/<id>.toml)"
)]
pub struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(
        about = "Every trigger with its last run, last error and seen count, and the files that do not load"
    )]
    List {
        #[arg(long)]
        json: bool,
    },
    #[command(
        about = "Write a trigger from TOML on stdin, validated and stamped with `v`; the previous version is kept"
    )]
    Set {
        id: String,
        #[arg(
            long,
            help = "This project only (triggers/projects/<project>/<id>.toml)"
        )]
        project: bool,
        #[arg(
            long,
            help = "This project until its next master starts (triggers/projects/<project>/temp/<id>.toml)"
        )]
        temp: bool,
    },
    #[command(about = "Remove a trigger file; the previous version is kept")]
    Rm {
        id: String,
        #[arg(long, help = "This project's file")]
        project: bool,
        #[arg(long, help = "This project's temporary file")]
        temp: bool,
    },
}

fn to_layer(project: bool, temp: bool) -> Layer {
    match (project, temp) {
        (_, true) => Layer::Temp,
        (true, false) => Layer::Project,
        (false, false) => Layer::User,
    }
}

#[derive(Serialize)]
pub struct Listed {
    pub id: String,
    pub source: &'static str,
    pub action: &'static str,
    pub every: String,
    pub file: String,
    pub temp: bool,
    pub last_run_ms: Option<u64>,
    pub next_run_ms: Option<u64>,
    pub last_error: Option<String>,
    pub seen: Option<usize>,
    pub fired: u64,
    pub events: Vec<FiredEvent>,
}

#[derive(Serialize)]
pub struct Broken {
    pub id: String,
    pub file: String,
    pub error: String,
}

#[derive(Serialize)]
pub struct Listing {
    pub triggers: Vec<Listed>,
    pub errors: Vec<Broken>,
}

pub struct TriggerCli;

impl TriggerCli {
    pub fn setup() -> Option<TriggerSetup> {
        let session = Shared::session().ok()?;
        Some(TriggerSetup {
            files: Self::files(&session),
            session,
        })
    }

    pub(crate) fn files(session: &Session) -> TriggerFiles {
        TriggerFiles::new(&session.config_home.join("rexomp"), &session.project)
    }

    pub fn listing(config_dir: &Path, project: &str, dir: &StateDir, session: u64) -> Listing {
        let loaded = TriggerFiles::new(config_dir, project).load();
        Listing {
            triggers: loaded
                .triggers
                .into_iter()
                .map(|defined| {
                    let record = TriggerRecord::read(dir, &defined.trigger.id);
                    let every =
                        u64::try_from(defined.trigger.every.as_millis()).unwrap_or(u64::MAX);
                    Listed {
                        source: defined.trigger.source.name(),
                        action: defined.trigger.action.name(),
                        every: Shared::age(every),
                        file: defined.file.display().to_string(),
                        temp: defined.layer == Layer::Temp,
                        fired: record.fired_in(session),
                        last_run_ms: record.last_run_ms,
                        next_run_ms: record.last_run_ms.map(|last| last.saturating_add(every)),
                        last_error: record.last_error,
                        seen: record.seen.map(|seen| seen.len()),
                        events: record.events,
                        id: defined.trigger.id,
                    }
                })
                .collect(),
            errors: loaded
                .errors
                .into_iter()
                .map(|error| Broken {
                    file: error.file.display().to_string(),
                    error: error.message,
                    id: error.id,
                })
                .collect(),
        }
    }

    fn lines(listing: &Listing, now: u64) -> Vec<String> {
        let triggers = listing.triggers.iter().flat_map(|listed| {
            let run = listed.last_run_ms.map_or_else(
                || "never run".to_owned(),
                |at| format!("last run {} ago", Shared::age(now.saturating_sub(at))),
            );
            let seen = listed
                .seen
                .map_or_else(|| "not seeded".to_owned(), |seen| format!("{seen} seen"));
            let temp = if listed.temp { " (temp)" } else { "" };
            [
                Some(format!(
                    "{}{temp}: {} → {}, every {} · {run} · {seen}",
                    listed.id, listed.source, listed.action, listed.every
                )),
                listed
                    .last_error
                    .as_ref()
                    .map(|error| format!("  last error: {error}")),
                Some(format!("  {}", listed.file)),
            ]
            .into_iter()
            .flatten()
        });
        let errors = listing.errors.iter().map(|broken| {
            format!(
                "{}: not loaded: {} ({})",
                broken.id, broken.error, broken.file
            )
        });
        let empty = (listing.triggers.is_empty() && listing.errors.is_empty()).then(|| {
            "No triggers. Write one with `rexomp trigger set <id>` (TOML on stdin).".to_owned()
        });
        triggers.chain(errors).chain(empty).collect()
    }
}

pub fn run(args: Args) -> ExitCode {
    let session = match Shared::session() {
        Ok(session) => session,
        Err(error) => return Shared::fail(error.message),
    };
    match args.command {
        Command::List { json } => {
            let listing = TriggerCli::listing(
                &session.config_home.join("rexomp"),
                &session.project,
                &session.dir,
                Overlay::read(&session.dir, &Kit)
                    .map(|overlay| overlay.state.session_started_at())
                    .unwrap_or(0),
            );
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&listing).unwrap_or_default()
                );
            } else {
                println!(
                    "{}",
                    TriggerCli::lines(&listing, SystemClock.millis()).join("\n")
                );
            }
            ExitCode::SUCCESS
        }
        Command::Set { id, project, temp } => {
            let text = match std::io::read_to_string(std::io::stdin()) {
                Ok(text) => text,
                Err(error) => return Shared::fail(error),
            };
            if text.trim().is_empty() {
                return Shared::fail("no trigger on stdin");
            }
            match TriggerCli::files(&session).set(&id, &text, to_layer(project, temp)) {
                Ok(file) => {
                    println!("wrote {}; the core picks it up", file.display());
                    ExitCode::SUCCESS
                }
                Err(error) => Shared::fail(format!("trigger {id}: {error}")),
            }
        }
        Command::Rm { id, project, temp } => {
            let layer = to_layer(project, temp);
            match TriggerCli::files(&session).remove(&id, layer) {
                Ok(Some(file)) => {
                    println!("removed {}", file.display());
                    ExitCode::SUCCESS
                }
                Ok(None) => Shared::fail(format!(
                    "no trigger {id} at {}",
                    TriggerCli::files(&session).file(&id, layer).display()
                )),
                Err(error) => Shared::fail(error),
            }
        }
    }
}
