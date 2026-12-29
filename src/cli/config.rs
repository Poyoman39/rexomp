//! `rexomp config`: inspect the layered config (§12.3), and change the user's own files
//! (`set`, `unset`, `add`, `remove`, `undo`) the way the setup agent does: validated first, with
//! history.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::Subcommand;
use rexomp_config::edit::{ConfigEdit, Scope, Selector};
use rexomp_config::{
    Diagnostic, LayerState, Loaded, Loader, Placement, Project, Severity, Sources, render,
};

use super::shared::{REX_AUTOBALANCE_WARNING, Shared};

/// Past this, the config falls back to the defaults (P1).
const DEADLINE: Duration = Duration::from_millis(500);

/// Inspect the merged configuration, or change your config file (never a repo file).
#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the merged config for a project.
    Show {
        /// A directory inside the project; defaults to the current directory.
        #[arg(long)]
        project: Option<PathBuf>,
        /// Show the layer, file, line and column each value comes from.
        #[arg(long)]
        origin: bool,
    },
    /// Validate every layer; exits 1 if any has errors.
    Check {
        #[arg(long)]
        project: Option<PathBuf>,
    },
    /// List the config layers in merge order, with their state.
    Path {
        #[arg(long)]
        project: Option<PathBuf>,
    },
    /// Set a key (dotted, e.g. `user.language`) in your config file; refused if invalid.
    Set {
        key: String,
        value: String,
        /// This project's file (`~/.config/rexomp/projects/<project>/config.toml`), not the global one.
        #[arg(long)]
        project: bool,
    },
    /// Remove a key from your config file.
    Unset {
        key: String,
        #[arg(long)]
        project: bool,
    },
    /// Append an entry to a list of tables (e.g. `worktree.tasks.list`), or create the subagent
    /// `subagents.<name>`; refused if invalid.
    Add {
        key: String,
        /// The entry as a JSON object: `{"label":"dev","command":"bun","args":["run","dev"]}`.
        #[arg(long)]
        json: String,
        #[arg(long)]
        project: bool,
    },
    /// Remove one entry from a list of tables, picked by `--match field=value` or `--index`.
    #[command(group = clap::ArgGroup::new("pick").required(true).args(["matching", "index"]))]
    Remove {
        key: String,
        /// `field=value`, e.g. `label=dev`; it must match exactly one entry.
        #[arg(long = "match", value_name = "FIELD=VALUE")]
        matching: Option<String>,
        /// The entry's position, 0 for the first.
        #[arg(long)]
        index: Option<usize>,
        #[arg(long)]
        project: bool,
    },
    /// The previous versions kept by `set`, `unset`, `add`, `remove` and `undo`.
    EditHistory {
        #[arg(long)]
        project: bool,
    },
    /// Restore the previous version of your config file.
    Undo {
        #[arg(long)]
        project: bool,
    },
}

pub fn run(args: Args) -> ExitCode {
    let (Command::Show { project, .. } | Command::Check { project } | Command::Path { project }) =
        &args.command
    else {
        return edit(args.command);
    };
    let project = match project {
        Some(dir) => Some(discover(dir).unwrap_or_else(|| project_at(dir))),
        None => std::env::current_dir().ok().and_then(|dir| discover(&dir)),
    };
    let Some(sources) = Sources::from_process(project) else {
        eprintln!("rexomp: no home directory");
        return ExitCode::FAILURE;
    };
    let loaded = Loader::default().load(&sources, DEADLINE);
    match args.command {
        Command::Show { origin, .. } => show(&loaded, &sources, origin),
        Command::Check { .. } => check(&loaded),
        Command::Path { .. } => path(&loaded),
        _ => ExitCode::FAILURE,
    }
}

fn edit(command: Command) -> ExitCode {
    let (Command::Set { project, .. }
    | Command::Unset { project, .. }
    | Command::Add { project, .. }
    | Command::Remove { project, .. }
    | Command::EditHistory { project }
    | Command::Undo { project }) = &command
    else {
        return ExitCode::FAILURE;
    };
    let scope = if *project {
        Scope::Project
    } else {
        Scope::Global
    };
    let here = std::env::current_dir().ok().and_then(|dir| discover(&dir));
    let Some(sources) = Sources::from_process(here) else {
        eprintln!("rexomp: no home directory");
        return ExitCode::FAILURE;
    };
    let Some(edit) = ConfigEdit::new(&sources, scope) else {
        eprintln!("rexomp: --project needs a project: run this inside its repository");
        return ExitCode::FAILURE;
    };
    let file = edit.file().display().to_string();
    let result = match command {
        Command::Set { key, value, .. } => edit
            .set(&key, &value)
            .map(|_| format!("set {key} = {value} in {file}")),
        Command::Unset { key, .. } => edit
            .unset(&key)
            .map(|_| format!("removed {key} from {file}")),
        Command::Add { key, json, .. } => edit
            .add(&key, &json)
            .map(|_| format!("added to {key} in {file}")),
        Command::Remove {
            key,
            matching,
            index,
            ..
        } => {
            let selector = match (matching, index) {
                (Some(text), _) => Selector::matching(&text),
                (None, Some(index)) => Some(Selector::Index(index)),
                (None, None) => None,
            };
            let Some(selector) = selector else {
                eprintln!("rexomp: --match takes field=value");
                return ExitCode::from(2);
            };
            edit.remove_entry(&key, &selector)
                .map(|_| format!("removed an entry from {key} in {file}"))
        }
        Command::Undo { .. } => edit
            .undo()
            .map(|version| format!("restored {file} as it was before {}", stamp(version.at))),
        Command::EditHistory { .. } => edit.history().map(|versions| {
            let mut out = format!(
                "{file}: {} previous version(s), newest first",
                versions.len()
            );
            for version in versions {
                let what = if version.absent { "no file" } else { "file" };
                out.push_str(&format!(
                    "\n  {}  {what}  {}",
                    stamp(version.at),
                    version.path.display()
                ));
            }
            out
        }),
        _ => return ExitCode::FAILURE,
    };
    match result {
        Ok(message) => {
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("rexomp: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Unix milliseconds as `YYYY-MM-DD HH:MM:SS` UTC.
fn stamp(ms: u64) -> String {
    let utc = rexomp_domain::calendar::Utc::from_millis(ms);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        utc.year, utc.month, utc.day, utc.hour, utc.minute, utc.second
    )
}

fn show(loaded: &Loaded, sources: &Sources, origin: bool) -> ExitCode {
    print_diagnostics(&loaded.diagnostics, Severity::Warning);
    match loaded.config.project() {
        Some(project) => println!("# project {} ({})", project.name, project.root.display()),
        None => println!("# no project: not inside a git repository"),
    }
    let notes = if Shared::is_rex_autobalance_on() {
        vec![("ui.subagent_layout", REX_AUTOBALANCE_WARNING)]
    } else {
        Vec::new()
    };
    print!("{}", render(loaded.config.tree(), origin, &notes));
    if let Some(project) = loaded.config.project() {
        let placement = loaded
            .config
            .placement(&project.root, sources.home.as_deref());
        let layout = match &placement {
            Placement::Sibling { .. } => "sibling",
            Placement::Zed { .. } => "zed",
        };
        let example = placement.path(&project.root, &project.name, "<slug>", "<branch>");
        println!("\n# new worktrees ({layout}): {}", example.display());
    }
    ExitCode::SUCCESS
}

fn check(loaded: &Loaded) -> ExitCode {
    path(loaded);
    if !loaded.diagnostics.is_empty() {
        println!();
    }
    print_diagnostics(&loaded.diagnostics, Severity::Note);
    let notes = loaded.diagnostics.len() - loaded.errors() - loaded.warnings();
    println!(
        "\n{} error(s), {} warning(s), {notes} rexomp 0.x setting(s) ignored",
        loaded.errors(),
        loaded.warnings()
    );
    if loaded.errors() > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn path(loaded: &Loaded) -> ExitCode {
    for status in &loaded.layers {
        let Some(file) = status.layer.file() else {
            continue;
        };
        let state = match &status.state {
            LayerState::Loaded => "loaded",
            LayerState::Missing => "missing",
            LayerState::LastGood => "invalid, last good version used",
            LayerState::Invalid => "invalid, skipped",
            LayerState::Unreadable(_) => "unreadable, skipped",
        };
        println!("{:<11} {}  ({state})", status.layer.label(), file.display());
    }
    ExitCode::SUCCESS
}

fn print_diagnostics(diagnostics: &[Diagnostic], min: Severity) {
    for diagnostic in diagnostics.iter().filter(|d| d.severity >= min) {
        if min == Severity::Note {
            println!("{diagnostic}");
        } else {
            eprintln!("rexomp: {diagnostic}");
        }
    }
}

/// An explicit `--project` outside git: its own directory acts as the root.
fn project_at(dir: &Path) -> Project {
    let root = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    Project {
        name: name(&root),
        root,
    }
}

/// The main checkout holding `dir` (§12.4).
fn discover(dir: &Path) -> Option<Project> {
    rexomp_store::paths::Project::discover(dir).map(|project| Project {
        root: project.root,
        name: project.name,
    })
}

fn name(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}
