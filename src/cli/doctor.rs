//! `rexomp doctor` (§9, §12.2): one fast, read-only pass over versions, the core, plugins, the
//! core log, the config, the terminal and the paths. Every probe has its own deadline and they
//! run side by side, so it answers within about a second with the core down or hung.

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use rexomp_pty::tty::{RESET_SCREEN, Tty};
use rexomp_rex::resume::Trust;
use serde::Serialize;

use super::core::CoreSection;
use super::shared::Shared;

const LOG_LINES: usize = 20;

/// Diagnose this install and project: versions, core, plugins, recent warnings, config,
/// terminal and paths. Read-only. Exits 1 when something is wrong.
#[derive(clap::Args)]
pub struct Args {
    /// The report as JSON.
    #[arg(long)]
    json: bool,
    /// Put this terminal back after a crash left it raw (no echo, keys garbled): echo, line
    /// editing, cursor, main screen. Changes nothing else.
    #[arg(long)]
    reset_tty: bool,
}

#[derive(Serialize)]
pub struct Report {
    pub healthy: bool,
    pub problems: Vec<String>,
    pub versions: Versions,
    pub update: Update,
    /// `None` outside a project.
    pub core: Option<CoreSection>,
    pub plugins: Vec<PluginRow>,
    /// The last warn and error lines of `core.log`, oldest first.
    pub log: Vec<String>,
    pub config: ConfigSection,
    /// Whether Rex may reopen rexomp's agents after its server restarts; `None` when it did not say.
    pub rex_trust: Option<Trust>,
    pub terminal: Terminal,
    pub paths: Paths,
}

#[derive(Serialize, Default)]
pub struct Versions {
    pub rexomp: String,
    pub omp: Tool,
    pub rex: Tool,
    pub dinoculus: Tool,
}

#[derive(Serialize, Default, PartialEq, Eq, Debug)]
pub struct Tool {
    pub version: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize)]
pub struct Update {
    /// `release`: the installer's receipt, it updates itself; `dev`: a cargo or dev install;
    /// `other`: the receipt belongs to another copy; `homebrew`: brew installed it, `brew upgrade` updates it.
    pub install: &'static str,
    pub receipt_prefix: Option<String>,
    pub channel: &'static str,
    pub auto: bool,
    /// Why auto-update is off.
    pub off_by: Option<&'static str>,
    pub last_check: Option<String>,
}

#[derive(Serialize, PartialEq, Eq, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum PluginState {
    /// Its process runs in the core.
    Running,
    /// Not started yet (started on first use), or the core is offline.
    Stopped,
    /// It crashed and is restarted with backoff.
    Crashed,
    /// The circuit breaker disabled it until the core restarts.
    Broken,
    /// Enabled but not loaded: `reason` says why.
    NotLoaded,
    /// Built-in, or personas only: nothing to run.
    Loaded,
    Disabled,
}

#[derive(Serialize, PartialEq, Eq, Debug)]
pub struct PluginRow {
    pub name: String,
    pub builtin: bool,
    pub state: PluginState,
    pub reason: Option<String>,
    pub pid: Option<u32>,
    pub crashes: usize,
    pub last_stderr: Option<String>,
}

#[derive(Serialize, Default)]
pub struct ConfigSection {
    pub files: Vec<ConfigFile>,
    /// Errors and warnings, `file:line:col: severity: message`.
    pub diagnostics: Vec<String>,
    /// rexomp 0.x settings ignored.
    pub ignored: usize,
}

#[derive(Serialize)]
pub struct ConfigFile {
    pub layer: &'static str,
    pub path: PathBuf,
    pub state: &'static str,
}

#[derive(Serialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Terminal {
    Ok,
    /// Echo or line editing is off: a crash left it raw.
    Raw,
    /// stdin is not a terminal.
    Absent,
}

#[derive(Serialize, Default)]
pub struct Paths {
    pub state: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub core_log: Option<PathBuf>,
    pub plugin_logs: Option<PathBuf>,
    pub socket: Option<PathBuf>,
    pub update_log: Option<PathBuf>,
}

pub struct Doctor;

impl Doctor {
    pub fn run(args: Args) -> ExitCode {
        if args.reset_tty {
            return Self::reset_tty();
        }
        let report = Self::gather();
        if args.json {
            match serde_json::to_string_pretty(&report) {
                Ok(text) => println!("{text}"),
                Err(error) => return Shared::fail(error),
            }
        } else {
            print!("{}", report.text());
        }
        if report.healthy {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        }
    }

    fn reset_tty() -> ExitCode {
        let stdin = io::stdin();
        let fd = std::os::fd::AsFd::as_fd(&stdin);
        if !stdin.is_terminal() {
            return Shared::fail("--reset-tty: stdin is not a terminal");
        }
        if let Err(error) = Tty::sane(fd) {
            return Shared::fail(format!("--reset-tty: {error}"));
        }
        let mut out = io::stdout();
        if out.is_terminal() {
            let _ = out.write_all(RESET_SCREEN.as_bytes());
        }
        println!("terminal reset: echo, line editing, cursor and main screen are back.");
        ExitCode::SUCCESS
    }
}

impl Report {
    pub fn with_problems(mut self) -> Report {
        self.problems = self.find_problems();
        self.healthy = self.problems.is_empty();
        self
    }

    fn find_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (name, tool) in [("omp", &self.versions.omp), ("rex", &self.versions.rex)] {
            if let Some(error) = &tool.error {
                problems.push(format!("{name}: {error}"));
            }
        }
        if let Some(prefix) = &self.update.receipt_prefix {
            problems.push(format!(
                "the install receipt points to {prefix}, not this binary: it never updates itself"
            ));
        }
        if let Some(core) = &self.core {
            problems.extend(core.problems());
        }
        for row in &self.plugins {
            let reason = row.reason.as_deref().unwrap_or("no reason given");
            match row.state {
                PluginState::NotLoaded => {
                    problems.push(format!("plugin {} not loaded: {reason}", row.name))
                }
                PluginState::Broken => problems.push(format!(
                    "plugin {} broken after {} crashes, disabled until the core restarts: {reason}",
                    row.name, row.crashes
                )),
                PluginState::Crashed => problems.push(format!(
                    "plugin {} crashed {}× (restarted with backoff): {reason}",
                    row.name, row.crashes
                )),
                _ => {}
            }
        }
        problems.extend(
            self.config
                .diagnostics
                .iter()
                .map(|d| format!("config {d}")),
        );
        if self.terminal == Terminal::Raw {
            problems.push(
                "this terminal is raw (no echo or line editing): `rexomp doctor --reset-tty`"
                    .to_owned(),
            );
        }
        problems
    }
}

mod probes;
mod text;

#[cfg(test)]
mod tests;
