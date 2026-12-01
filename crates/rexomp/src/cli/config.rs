//! `rexomp-next config`: inspect the layered config (§12.3). Read-only.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::Subcommand;
use rexomp_config::{
    Diagnostic, LayerState, Loaded, Loader, Placement, Project, Severity, Sources, render,
};

/// Past this, the config falls back to the defaults (P1).
const DEADLINE: Duration = Duration::from_millis(500);

/// Inspect the merged configuration; never writes any file.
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
}

pub fn run(args: Args) -> ExitCode {
    let (Command::Show { project, .. } | Command::Check { project } | Command::Path { project }) =
        &args.command;
    let project = match project {
        Some(dir) => Some(discover(dir).unwrap_or_else(|| project_at(dir))),
        None => std::env::current_dir().ok().and_then(|dir| discover(&dir)),
    };
    let Some(sources) = Sources::from_process(project) else {
        eprintln!("rexomp-next: no home directory");
        return ExitCode::FAILURE;
    };
    let loaded = Loader::default().load(&sources, DEADLINE);
    match args.command {
        Command::Show { origin, .. } => show(&loaded, &sources, origin),
        Command::Check { .. } => check(&loaded),
        Command::Path { .. } => path(&loaded),
    }
}

fn show(loaded: &Loaded, sources: &Sources, origin: bool) -> ExitCode {
    print_diagnostics(&loaded.diagnostics, Severity::Warning);
    match loaded.config.project() {
        Some(project) => println!("# project {} ({})", project.name, project.root.display()),
        None => println!("# no project: not inside a git repository"),
    }
    print!("{}", render(loaded.config.tree(), origin));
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
            eprintln!("rexomp-next: {diagnostic}");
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
