//! `rexomp doctor` (§9, §12.2): one fast, read-only pass over versions, the core, plugins, the
//! core log, the config, the terminal and the paths. Every probe has its own deadline and they
//! run side by side, so it answers within about a second with the core down or hung.

use std::fs::File;
use std::io::{self, IsTerminal, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use rexomp_client::plugins::ClientPlugins;
use rexomp_client::updates::{self, UpdateFiles};
use rexomp_config::{LayerState, Loaded, Loader, Severity, Sources};
use rexomp_domain::update::{Channel, Receipt};
use rexomp_exec::cmd::{Cmd, Runner, System};
use rexomp_plugin::catalog::Catalog;
use rexomp_plugin::manifest::Manifest;
use rexomp_proto::rpc::method;
use rexomp_pty::tty::{RESET_SCREEN, Tty};
use rexomp_store::paths::{Project, StateDir};
use serde::Serialize;
use serde_json::Value;

use super::core::CoreSection;
use super::plugin::PluginCli;
use super::shared::Shared;
use super::update::UpdateCli;

/// `omp --version` and `rex version` give up after this.
const TOOL_DEADLINE: Duration = Duration::from_millis(700);
const CONFIG_DEADLINE: Duration = Duration::from_millis(500);
const LOG_LINES: usize = 20;
/// Only the end of a log is read.
const LOG_TAIL: u64 = 256 * 1024;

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

    fn gather() -> Report {
        let cwd = std::env::current_dir().ok();
        let root = std::env::var_os("REXOMP_ROOT_PATH")
            .map(PathBuf::from)
            .filter(|root| root.is_dir())
            .or_else(|| cwd.as_deref().and_then(Project::root));
        let project = root.as_deref().map(Project::at);
        let dir = Shared::state_dir().ok();
        let sources = Sources::from_process(project.map(|project| rexomp_config::Project {
            root: project.root,
            name: project.name,
        }));
        let (omp, rex, dinoculus, core, plugin_status, receipt, loaded) =
            std::thread::scope(|scope| {
                let omp = scope.spawn(|| Self::omp(&System));
                let rex = scope.spawn(|| Self::rex(&System));
                let dinoculus = scope.spawn(|| Self::dinoculus(&System));
                let core = scope.spawn(|| dir.as_ref().map(CoreSection::read));
                let plugins = scope.spawn(|| {
                    dir.as_ref()
                        .and_then(|dir| PluginCli::core(dir, method::PLUGIN_STATUS))
                });
                let receipt = scope.spawn(UpdateCli::receipt);
                let loaded = sources
                    .as_ref()
                    .map(|sources| Loader::default().load(sources, CONFIG_DEADLINE));
                let join = |handle: std::thread::ScopedJoinHandle<'_, Tool>| {
                    handle.join().unwrap_or_default()
                };
                (
                    join(omp),
                    join(rex),
                    join(dinoculus),
                    core.join().ok().flatten(),
                    plugins.join().ok().flatten(),
                    receipt.join().unwrap_or(Receipt::Missing),
                    loaded,
                )
            });
        let config_dir = sources
            .as_ref()
            .map(|sources| sources.config_home.join("rexomp"));
        let plugins = match (&loaded, &config_dir) {
            (Some(loaded), Some(config_dir)) => {
                let logs = dir.as_ref().map(ClientPlugins::logs);
                let path = std::env::var_os("PATH");
                Self::plugins(
                    &ClientPlugins::catalog(config_dir),
                    &loaded.config.plugins_enabled(),
                    plugin_status.as_ref(),
                    &|name| {
                        logs.as_ref()
                            .and_then(|logs| Self::last_line(&logs.join(format!("{name}.log"))))
                    },
                    &|manifest| Self::missing_command(manifest, path.as_deref()),
                )
            }
            _ => Vec::new(),
        };
        let update_files = UpdateFiles::from_env();
        let no_update_env = std::env::var_os("REXOMP_NO_UPDATE")
            .is_some_and(|value| !value.is_empty() && value != "0");
        let update = Self::update(
            receipt,
            loaded.as_ref().is_none_or(|l| l.config.auto_update()),
            no_update_env,
            update_files
                .as_ref()
                .and_then(|files| Self::last_line(&files.log())),
        );
        let stdin = io::stdin();
        let terminal = match Tty::raw(std::os::fd::AsFd::as_fd(&stdin)) {
            None => Terminal::Absent,
            Some(true) => Terminal::Raw,
            Some(false) => Terminal::Ok,
        };
        let paths = Paths {
            state: dir.as_ref().map(|dir| dir.path().to_owned()),
            config: config_dir,
            core_log: dir.as_ref().map(StateDir::core_log),
            plugin_logs: dir.as_ref().map(ClientPlugins::logs),
            socket: dir.as_ref().map(StateDir::socket),
            update_log: update_files.as_ref().map(UpdateFiles::log),
        };
        let log = dir
            .as_ref()
            .and_then(|dir| Self::tail(&dir.core_log()))
            .map(|text| Self::warnings(&text, LOG_LINES))
            .unwrap_or_default();
        Report::new(
            Versions {
                rexomp: updates::VERSION.to_owned(),
                omp,
                rex,
                dinoculus,
            },
            update,
            core.and_then(Result::ok),
            plugins,
            log,
            loaded.as_ref().map(Self::config).unwrap_or_default(),
            terminal,
            paths,
        )
    }

    pub fn omp(runner: &dyn Runner) -> Tool {
        Self::tool(
            runner,
            Cmd::new("omp", TOOL_DEADLINE).arg("--version"),
            |out| out.trim().trim_start_matches("omp/").to_owned(),
        )
    }

    /// The Rex command-line client; `--autostart=false` so it never starts a server.
    pub fn rex(runner: &dyn Runner) -> Tool {
        Self::tool(
            runner,
            Cmd::new("rex", TOOL_DEADLINE).args(["version", "--autostart=false"]),
            |out| {
                let first = out.lines().next().unwrap_or_default().trim();
                first.strip_prefix("rex ").unwrap_or(first).to_owned()
            },
        )
    }

    pub fn dinoculus(runner: &dyn Runner) -> Tool {
        Self::tool(
            runner,
            Cmd::new("dinoculus", TOOL_DEADLINE).arg("--version"),
            |out| out.trim().trim_start_matches("dinoculus ").to_owned(),
        )
    }

    fn tool(runner: &dyn Runner, cmd: Cmd, parse: impl Fn(&str) -> String) -> Tool {
        match runner.run(&cmd) {
            Ok(out) if out.success() && !out.stdout.trim().is_empty() => Tool {
                version: Some(parse(&out.stdout)),
                error: None,
            },
            Ok(out) => Tool {
                version: None,
                error: Some(format!(
                    "{cmd} exited {}: {}",
                    out.code,
                    out.stderr.lines().next().unwrap_or_default().trim()
                )),
            },
            Err(error) => Tool {
                version: None,
                error: Some(error.to_string()),
            },
        }
    }

    pub fn update(
        receipt: Receipt,
        auto_config: bool,
        no_update_env: bool,
        last_check: Option<String>,
    ) -> Update {
        let (install, receipt_prefix) = match receipt {
            Receipt::Ours => ("release", None),
            Receipt::Missing => ("dev", None),
            Receipt::Other { prefix } => ("other", Some(prefix)),
            Receipt::Homebrew => ("homebrew", None),
        };
        let off_by = if !auto_config {
            Some("update.auto = false")
        } else if no_update_env {
            Some("REXOMP_NO_UPDATE")
        } else if install == "homebrew" {
            Some("installed with Homebrew")
        } else if install != "release" {
            Some("no install receipt for this binary")
        } else {
            None
        };
        Update {
            install,
            receipt_prefix,
            channel: match Channel::of(&updates::running()) {
                Channel::Stable => "stable",
                Channel::Prerelease => "prerelease",
            },
            auto: off_by.is_none(),
            off_by,
            last_check,
        }
    }

    /// Every catalog plugin, enabled ones first state by state; `core` is the core's
    /// `plugin.status` answer, `None` when it is offline.
    pub fn plugins(
        catalog: &Catalog,
        enabled: &[String],
        core: Option<&Value>,
        last_stderr: &dyn Fn(&str) -> Option<String>,
        missing_command: &dyn Fn(&Manifest) -> Option<String>,
    ) -> Vec<PluginRow> {
        let mut rows: Vec<PluginRow> = catalog
            .entries
            .iter()
            .map(|entry| {
                let on = enabled.contains(&entry.name);
                let status = core.and_then(|core| core.get(&entry.name));
                let mut row = PluginRow {
                    name: entry.name.clone(),
                    builtin: entry.builtin,
                    state: PluginState::Disabled,
                    reason: entry.manifest.as_ref().err().cloned(),
                    pid: None,
                    crashes: 0,
                    last_stderr: None,
                };
                if !on {
                    return row;
                }
                let manifest = match &entry.manifest {
                    Ok(manifest) => manifest,
                    Err(_) => {
                        row.state = PluginState::NotLoaded;
                        return row;
                    }
                };
                if let Some(problem) = status.and_then(|s| s["problem"].as_str()) {
                    row.state = PluginState::NotLoaded;
                    row.reason = Some(problem.to_owned());
                    return row;
                }
                if entry.builtin || manifest.command.is_empty() {
                    row.state = PluginState::Loaded;
                    return row;
                }
                let flag = |key: &str| status.and_then(|s| s[key].as_bool()) == Some(true);
                row.pid = status
                    .and_then(|s| s["pid"].as_u64())
                    .and_then(|pid| u32::try_from(pid).ok());
                row.crashes = status
                    .and_then(|s| s["crashes"].as_u64())
                    .map_or(0, |n| n as usize);
                row.state = if flag("broken") {
                    PluginState::Broken
                } else if flag("running") {
                    PluginState::Running
                } else if row.crashes > 0 {
                    PluginState::Crashed
                } else {
                    PluginState::Stopped
                };
                if row.state == PluginState::Stopped {
                    row.reason = Some(match missing_command(manifest) {
                        Some(missing) => {
                            row.state = PluginState::NotLoaded;
                            missing
                        }
                        None if core.is_none() => "the core is offline".to_owned(),
                        None => "starts on first use".to_owned(),
                    });
                }
                if matches!(row.state, PluginState::Broken | PluginState::Crashed) {
                    row.reason = status
                        .and_then(|s| s["last_error"].as_str())
                        .map(str::to_owned);
                    row.last_stderr = last_stderr(&entry.name);
                }
                row
            })
            .collect();
        for name in enabled {
            if catalog.get(name).is_none() {
                rows.push(PluginRow {
                    name: name.clone(),
                    builtin: false,
                    state: PluginState::NotLoaded,
                    reason: Some("not installed".to_owned()),
                    pid: None,
                    crashes: 0,
                    last_stderr: None,
                });
            }
        }
        rows.sort_by_key(|row| row.state == PluginState::Disabled);
        rows
    }

    /// Why the plugin's command cannot start: run in its directory, a bare name found on `PATH`.
    pub fn missing_command(manifest: &Manifest, path: Option<&std::ffi::OsStr>) -> Option<String> {
        let program = manifest.command.first()?;
        let executable = |file: &Path| {
            file.metadata()
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        };
        let found = if program.contains('/') {
            manifest
                .dir
                .as_ref()
                .is_some_and(|dir| executable(&dir.join(program)))
        } else {
            path.is_some_and(|path| {
                std::env::split_paths(path).any(|dir| executable(&dir.join(program)))
            })
        };
        (!found).then(|| format!("command `{program}` not found or not executable"))
    }

    pub fn config(loaded: &Loaded) -> ConfigSection {
        ConfigSection {
            files: loaded
                .layers
                .iter()
                .filter_map(|status| {
                    Some(ConfigFile {
                        layer: status.layer.label(),
                        path: status.layer.file()?.to_owned(),
                        state: match &status.state {
                            LayerState::Loaded => "loaded",
                            LayerState::Missing => "missing",
                            LayerState::LastGood => "invalid, last good version used",
                            LayerState::Invalid => "invalid, skipped",
                            LayerState::Unreadable(_) => "unreadable, skipped",
                        },
                    })
                })
                .collect(),
            diagnostics: loaded
                .diagnostics
                .iter()
                .filter(|d| d.severity >= Severity::Warning)
                .map(ToString::to_string)
                .collect(),
            ignored: loaded.diagnostics.len() - loaded.errors() - loaded.warnings(),
        }
    }

    /// The last `count` warn and error lines of a tracing log, oldest first.
    pub fn warnings(text: &str, count: usize) -> Vec<String> {
        let mut lines: Vec<String> = text
            .lines()
            .rev()
            .filter(|line| line.contains(" WARN ") || line.contains(" ERROR "))
            .take(count)
            .map(str::to_owned)
            .collect();
        lines.reverse();
        lines
    }

    fn tail(path: &Path) -> Option<String> {
        let mut file = File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(LOG_TAIL)))
            .ok()?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn last_line(path: &Path) -> Option<String> {
        Self::tail(path)?
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map(str::to_owned)
    }
}

impl Report {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        versions: Versions,
        update: Update,
        core: Option<CoreSection>,
        plugins: Vec<PluginRow>,
        log: Vec<String>,
        config: ConfigSection,
        terminal: Terminal,
        paths: Paths,
    ) -> Report {
        let mut report = Report {
            healthy: true,
            problems: Vec::new(),
            versions,
            update,
            core,
            plugins,
            log,
            config,
            terminal,
            paths,
        };
        report.problems = report.find_problems();
        report.healthy = report.problems.is_empty();
        report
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

    pub fn text(&self) -> String {
        let mut out = String::new();
        let mut line = |text: String| {
            out.push_str(&text);
            out.push('\n');
        };
        let tool = |tool: &Tool| match (&tool.version, &tool.error) {
            (Some(version), _) => version.clone(),
            (None, Some(error)) => format!("not found: {error}"),
            (None, None) => "unknown".to_owned(),
        };
        line("versions".to_owned());
        line(format!("  rexomp      {}", self.versions.rexomp));
        line(format!("  omp         {}", tool(&self.versions.omp)));
        line(format!("  rex         {}", tool(&self.versions.rex)));
        line(format!(
            "  dinoculus   {}",
            self.versions
                .dinoculus
                .version
                .as_deref()
                .unwrap_or("not installed (optional, for rexomp review)")
        ));
        let install = match (self.update.install, &self.update.receipt_prefix) {
            ("release", _) => "release install".to_owned(),
            ("homebrew", _) => "Homebrew install".to_owned(),
            (_, Some(prefix)) => format!("receipt of another copy ({prefix})"),
            _ => "dev or cargo install (no receipt)".to_owned(),
        };
        let auto = match self.update.off_by {
            None => "auto-update on".to_owned(),
            Some(why) => format!("auto-update off ({why})"),
        };
        line(format!(
            "  install     {install}, {} channel, {auto}",
            self.update.channel
        ));
        if let Some(last) = &self.update.last_check {
            line(format!("  last check  {last}"));
        }

        line("core".to_owned());
        match &self.core {
            Some(core) => {
                for text in core.lines() {
                    line(format!("  {text}"));
                }
            }
            None => line("  no project here: run it inside a repository".to_owned()),
        }

        line("plugins".to_owned());
        for row in &self.plugins {
            let state = match row.state {
                PluginState::Running => format!("running (pid {})", row.pid.unwrap_or(0)),
                PluginState::Stopped => "stopped".to_owned(),
                PluginState::Crashed => {
                    format!("crashed {}× (restarted with backoff)", row.crashes)
                }
                PluginState::Broken => format!(
                    "broken after {} crashes, disabled until the core restarts",
                    row.crashes
                ),
                PluginState::NotLoaded => "not loaded".to_owned(),
                PluginState::Loaded if row.builtin => "built-in".to_owned(),
                PluginState::Loaded => "loaded (no process)".to_owned(),
                PluginState::Disabled => "disabled".to_owned(),
            };
            let reason = row
                .reason
                .as_deref()
                .map(|reason| format!(": {reason}"))
                .unwrap_or_default();
            line(format!("  {:<15} {state}{reason}", row.name));
            if let Some(stderr) = &row.last_stderr {
                line(format!("  {:<15} last stderr: {stderr}", ""));
            }
        }

        line(format!(
            "log (last {LOG_LINES} warn/error lines of core.log)"
        ));
        if self.log.is_empty() {
            line("  none".to_owned());
        }
        for text in &self.log {
            line(format!("  {text}"));
        }

        line("config".to_owned());
        for file in &self.config.files {
            line(format!(
                "  {:<11} {} ({})",
                file.layer,
                file.path.display(),
                file.state
            ));
        }
        for diagnostic in &self.config.diagnostics {
            line(format!("  {diagnostic}"));
        }
        if self.config.ignored > 0 {
            line(format!(
                "  {} rexomp 0.x setting(s) ignored",
                self.config.ignored
            ));
        }

        line("terminal".to_owned());
        line(match self.terminal {
            Terminal::Ok => "  ok".to_owned(),
            Terminal::Raw => "  raw (no echo or line editing)".to_owned(),
            Terminal::Absent => "  stdin is not a terminal".to_owned(),
        });
        line(
            "  a terminal left broken by a crash (no echo, garbled keys): rexomp doctor --reset-tty"
                .to_owned(),
        );

        line("paths".to_owned());
        for (label, path) in [
            ("state", &self.paths.state),
            ("config", &self.paths.config),
            ("core log", &self.paths.core_log),
            ("plugin logs", &self.paths.plugin_logs),
            ("socket", &self.paths.socket),
            ("update log", &self.paths.update_log),
        ] {
            if let Some(path) = path {
                line(format!("  {label:<11} {}", path.display()));
            }
        }

        if self.healthy {
            line("healthy".to_owned());
        } else {
            line(format!("{} problem(s)", self.problems.len()));
            for problem in &self.problems {
                line(format!("  - {problem}"));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;

    use rexomp_config::{Loader, Sources};
    use rexomp_domain::ids::OpId;
    use rexomp_domain::update::Receipt;
    use rexomp_exec::cmd::{Cmd, ExecError, Output, Runner};
    use rexomp_plugin::catalog::{Catalog, Entry};
    use rexomp_plugin::manifest::Manifest;
    use rexomp_store::intents::RejectedIntent;
    use rexomp_store::status::StatusReport;
    use serde_json::json;

    use super::*;
    use crate::cli::core::{CoreProcessState, CoreSection};

    /// Answers by program name; a missing name fails to spawn.
    struct Fake(Mutex<Vec<(&'static str, Result<Output, ()>)>>);

    impl Runner for Fake {
        fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
            let program = cmd.program().to_string_lossy().into_owned();
            let answers = self.0.lock().unwrap();
            match answers.iter().find(|(name, _)| *name == program) {
                Some((_, Ok(output))) => Ok(output.clone()),
                Some((_, Err(()))) => Err(ExecError::Timeout {
                    cmd: cmd.to_string(),
                    after: cmd.deadline(),
                }),
                None => Err(ExecError::Spawn {
                    cmd: cmd.to_string(),
                    source: std::io::Error::from(std::io::ErrorKind::NotFound),
                }),
            }
        }
    }

    fn out(stdout: &str) -> Result<Output, ()> {
        Ok(Output {
            code: 0,
            stdout: stdout.to_owned(),
            stderr: String::new(),
        })
    }

    fn update() -> Update {
        Doctor::update(Receipt::Ours, true, false, None)
    }

    fn report(
        versions: Versions,
        core: Option<CoreSection>,
        plugins: Vec<PluginRow>,
        config: ConfigSection,
        terminal: Terminal,
    ) -> Report {
        Report::new(
            versions,
            update(),
            core,
            plugins,
            Vec::new(),
            config,
            terminal,
            Paths::default(),
        )
    }

    fn versions() -> Versions {
        let found = |v: &str| Tool {
            version: Some(v.to_owned()),
            error: None,
        };
        Versions {
            rexomp: "1.0.0".to_owned(),
            omp: found("19.4.0"),
            rex: found("0.1.0"),
            dinoculus: found("0.1.0"),
        }
    }

    fn healthy() -> Report {
        report(
            versions(),
            None,
            Vec::new(),
            ConfigSection::default(),
            Terminal::Ok,
        )
    }

    #[test]
    fn a_missing_dinoculus_is_shown_but_never_a_problem() {
        let versions = Versions {
            dinoculus: Doctor::dinoculus(&Fake(Mutex::new(Vec::new()))),
            ..versions()
        };
        let report = report(
            versions,
            None,
            Vec::new(),
            ConfigSection::default(),
            Terminal::Ok,
        );
        assert!(report.healthy, "{:?}", report.problems);
        assert!(
            report
                .text()
                .contains("dinoculus   not installed (optional, for rexomp review)")
        );
    }

    #[test]
    fn versions_parse_omp_and_rex_and_name_a_missing_or_hung_tool() {
        let fake = Fake(Mutex::new(vec![
            ("omp", out("omp/19.4.0\n")),
            ("rex", out("rex 0.1.0-preview.25\ncommit: abc\n")),
            ("dinoculus", out("dinoculus 0.2.0\n")),
        ]));
        assert_eq!(Doctor::dinoculus(&fake).version.as_deref(), Some("0.2.0"));
        assert_eq!(Doctor::omp(&fake).version.as_deref(), Some("19.4.0"));
        assert_eq!(
            Doctor::rex(&fake).version.as_deref(),
            Some("0.1.0-preview.25")
        );
        let hung = Fake(Mutex::new(vec![("omp", Err(()))]));
        assert!(Doctor::omp(&hung).error.unwrap().contains("did not finish"));
        let missing = Doctor::rex(&hung);
        assert_eq!(missing.version, None);
        let mut versions = versions();
        versions.rex = missing;
        let report = report(
            versions,
            None,
            Vec::new(),
            ConfigSection::default(),
            Terminal::Ok,
        );
        assert!(!report.healthy);
        assert!(
            report.problems[0].starts_with("rex: "),
            "{:?}",
            report.problems
        );
    }

    #[test]
    fn update_says_install_kind_and_why_auto_update_is_off() {
        let ours = update();
        assert_eq!(
            (ours.install, ours.auto, ours.off_by),
            ("release", true, None)
        );
        let dev = Doctor::update(Receipt::Missing, true, false, Some("[t] up to date".into()));
        assert_eq!(dev.install, "dev");
        assert!(!dev.auto);
        assert_eq!(dev.last_check.as_deref(), Some("[t] up to date"));
        let brew = Doctor::update(Receipt::Homebrew, true, false, None);
        assert_eq!(
            (brew.install, brew.off_by),
            ("homebrew", Some("installed with Homebrew"))
        );
        assert_eq!(
            Doctor::update(Receipt::Ours, false, true, None).off_by,
            Some("update.auto = false")
        );
        assert_eq!(
            Doctor::update(Receipt::Ours, true, true, None).off_by,
            Some("REXOMP_NO_UPDATE")
        );
        let other = Doctor::update(
            Receipt::Other {
                prefix: "/opt".into(),
            },
            true,
            false,
            None,
        );
        let mut report = healthy();
        report.update = other;
        assert!(report.find_problems()[0].contains("/opt"));
    }

    fn status(pending: usize) -> StatusReport {
        let id = OpId::next(1_000, 7, None);
        StatusReport {
            leader_pid: None,
            pending,
            oldest_pending: (pending > 0).then_some(id),
            last_applied: None,
            rejected: vec![(
                id,
                RejectedIntent {
                    reason: "slug taken".to_owned(),
                    rejected_at: 1_000,
                    intent: json!({ "op": { "type": "RexompTabSpawned" } }),
                },
            )],
            last_error: Some("boom".to_owned()),
        }
    }

    fn core(process: CoreProcessState, pending: usize) -> CoreSection {
        CoreSection::of(process, PathBuf::from("/state"), status(pending), 61_000)
    }

    #[test]
    fn core_offline_with_pending_or_unresponsive_is_a_problem_history_is_not() {
        let running = CoreProcessState::Running {
            pid: 9,
            version: env!("CARGO_PKG_VERSION").into(),
            subscribers: 1,
            masters: 1,
        };
        let fine = core(running, 2);
        assert!(fine.problems().is_empty());
        let lines = fine.lines().join("\n");
        assert!(
            lines.contains(&format!("running (pid 9, v{}", env!("CARGO_PKG_VERSION"))),
            "{lines}"
        );
        assert!(lines.contains("pending     2, oldest 1m ago"), "{lines}");
        assert!(lines.contains("RexompTabSpawned: slug taken"), "{lines}");
        assert!(lines.contains("last error  boom"), "{lines}");
        assert!(!lines.contains("core offline"));
        assert!(core(CoreProcessState::Offline, 0).problems().is_empty());
        let outdated = core(
            CoreProcessState::Running {
                pid: 9,
                version: "0.0.1".into(),
                subscribers: 0,
                masters: 0,
            },
            0,
        );
        assert!(outdated.problems()[0].contains("runs v0.0.1"));
        let offline = core(CoreProcessState::Offline, 3);
        assert!(
            offline
                .lines()
                .join("\n")
                .contains("core offline · 3 pending")
        );
        assert!(offline.problems()[0].contains("3 pending"));
        let hung = core(CoreProcessState::Unresponsive { pid: 4 }, 0);
        assert!(hung.problems()[0].contains("pid 4"));
        let report = report(
            versions(),
            Some(hung),
            Vec::new(),
            ConfigSection::default(),
            Terminal::Ok,
        );
        assert!(!report.healthy);
    }

    fn manifest(name: &str, command: &str, dir: &Path) -> Manifest {
        let mut manifest = Manifest::parse(&format!(
            "name = \"{name}\"\nversion = \"0.1.0\"\napi = 1\ndescription = \"d\"\ncommand = [{command}]\n"
        ))
        .unwrap();
        manifest.dir = Some(dir.join(name));
        manifest
    }

    fn entry(name: &str, manifest: Result<Manifest, String>) -> Entry {
        Entry {
            name: name.to_owned(),
            builtin: false,
            manifest,
        }
    }

    #[test]
    fn plugins_have_a_state_and_say_why_one_is_not_loaded() {
        let tmp = tempfile::tempdir().unwrap();
        let ok = |name: &str| manifest(name, "\"python3\", \"p.py\"", tmp.path());
        let mut catalog = Catalog {
            entries: vec![
                Entry {
                    name: "scripts".into(),
                    builtin: true,
                    manifest: Ok(
                        Manifest::parse("name = \"scripts\"\nversion = \"1\"\napi = 1\n").unwrap(),
                    ),
                },
                entry("good", Ok(ok("good"))),
                entry("lazy", Ok(ok("lazy"))),
                entry("gone", Ok(manifest("gone", "\"./nope\"", tmp.path()))),
                entry("flaky", Ok(ok("flaky"))),
                entry("dead", Ok(ok("dead"))),
                entry(
                    "old",
                    Err("old/plugin.toml: plugin API 2, this rexomp speaks 1".into()),
                ),
                entry("off", Err("off/plugin.toml: bad".into())),
            ],
        };
        catalog.entries.push(entry("refused", Ok(ok("refused"))));
        let enabled: Vec<String> = [
            "scripts", "good", "lazy", "gone", "flaky", "dead", "old", "refused", "ghost",
        ]
        .map(String::from)
        .to_vec();
        let core = json!({
            "good": { "running": true, "pid": 42, "crashes": 0, "broken": false },
            "flaky": { "running": false, "crashes": 2, "broken": false, "last_error": "exit 1" },
            "dead": { "running": false, "crashes": 5, "broken": true, "last_error": "exit 2" },
            "refused": { "problem": "cannot be created" },
        });
        let missing = |m: &Manifest| Doctor::missing_command(m, Some("/nowhere".as_ref()));
        let rows = Doctor::plugins(
            &catalog,
            &enabled,
            Some(&core),
            &|name| Some(format!("{name}: Traceback")),
            &|m| {
                // Only the `./nope` command is missing here; python3 is assumed found.
                (m.command[0] == "./nope").then(|| missing(m)).flatten()
            },
        );
        let by = |name: &str| rows.iter().find(|r| r.name == name).unwrap();
        assert_eq!(by("scripts").state, PluginState::Loaded);
        assert_eq!(
            (by("good").state, by("good").pid),
            (PluginState::Running, Some(42))
        );
        assert_eq!(by("lazy").state, PluginState::Stopped);
        assert_eq!(by("gone").state, PluginState::NotLoaded);
        assert!(
            by("gone")
                .reason
                .as_deref()
                .unwrap()
                .contains("`./nope` not found")
        );
        assert_eq!(by("flaky").state, PluginState::Crashed);
        assert_eq!(by("dead").state, PluginState::Broken);
        assert_eq!(by("dead").reason.as_deref(), Some("exit 2"));
        assert_eq!(by("dead").last_stderr.as_deref(), Some("dead: Traceback"));
        assert_eq!(by("old").state, PluginState::NotLoaded);
        assert!(
            by("old")
                .reason
                .as_deref()
                .unwrap()
                .contains("plugin API 2")
        );
        assert_eq!(by("refused").reason.as_deref(), Some("cannot be created"));
        assert_eq!(by("ghost").reason.as_deref(), Some("not installed"));
        assert_eq!(by("off").state, PluginState::Disabled);
        assert_eq!(rows.last().unwrap().name, "off");

        let report = report(
            versions(),
            None,
            rows,
            ConfigSection::default(),
            Terminal::Ok,
        );
        // gone, flaky, dead, old, refused, ghost; a disabled plugin's bad manifest is not one.
        assert_eq!(report.problems.len(), 6, "{:?}", report.problems);
        let text = report.text();
        assert!(
            text.contains("old             not loaded: old/plugin.toml: plugin API 2"),
            "{text}"
        );
        assert!(text.contains("last stderr: dead: Traceback"), "{text}");
    }

    #[test]
    fn core_offline_leaves_external_plugins_stopped() {
        let tmp = tempfile::tempdir().unwrap();
        let catalog = Catalog {
            entries: vec![entry("p", Ok(manifest("p", "\"sh\"", tmp.path())))],
        };
        let rows = Doctor::plugins(&catalog, &["p".into()], None, &|_| None, &|_| None);
        assert_eq!(rows[0].state, PluginState::Stopped);
    }

    #[test]
    fn missing_command_looks_in_the_plugin_dir_then_on_path() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("p");
        std::fs::create_dir_all(&dir).unwrap();
        let run = dir.join("run");
        std::fs::write(&run, "#!/bin/sh\n").unwrap();
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("tool"), "").unwrap();
        std::fs::set_permissions(bin.join("tool"), std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = bin.as_os_str();
        let check = |command: &str| {
            Doctor::missing_command(&manifest("p", command, tmp.path()), Some(path))
        };
        assert!(check("\"./run\"").unwrap().contains("not executable"));
        std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(check("\"./run\""), None);
        assert_eq!(check("\"tool\""), None);
        assert!(check("\"nope\"").is_some());
    }

    #[test]
    fn log_keeps_the_last_warn_and_error_lines_oldest_first() {
        let mut text = String::new();
        for i in 0..30 {
            text.push_str(&format!("2026-12-01T00:00:{i:02}Z  INFO core: tick {i}\n"));
            text.push_str(&format!("2026-12-01T00:00:{i:02}Z  WARN core: slow {i}\n"));
        }
        text.push_str("2026-12-01T00:01:00Z ERROR core: boom\n");
        let lines = Doctor::warnings(&text, 20);
        assert_eq!(lines.len(), 20);
        assert!(lines[0].ends_with("slow 11"));
        assert!(lines[19].ends_with("boom"));
        assert!(lines.iter().all(|l| !l.contains("INFO")));
    }

    #[test]
    fn config_lists_files_and_invalid_values_with_their_line() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("rexomp");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.toml"), "\n[update]\nauto = \"yes\"\n").unwrap();
        let sources = Sources {
            config_home: tmp.path().to_owned(),
            home: None,
            project: None,
            env: Vec::new(),
        };
        let loaded = Loader::default().load(&sources, std::time::Duration::from_secs(5));
        let config = Doctor::config(&loaded);
        assert_eq!(config.files[0].state, "loaded");
        assert_eq!(config.diagnostics.len(), 1, "{:?}", config.diagnostics);
        assert!(
            config.diagnostics[0].contains("config.toml:3:"),
            "{:?}",
            config.diagnostics
        );
        let report = report(versions(), None, Vec::new(), config, Terminal::Ok);
        assert!(report.problems[0].starts_with("config "));
    }

    #[test]
    fn raw_terminal_is_a_problem_and_the_reset_hint_is_always_shown() {
        let raw = report(
            versions(),
            None,
            Vec::new(),
            ConfigSection::default(),
            Terminal::Raw,
        );
        assert!(raw.problems[0].contains("--reset-tty"));
        assert!(healthy().text().contains("rexomp doctor --reset-tty"));
    }

    #[test]
    fn healthy_only_without_problems_and_json_says_so() {
        let fine = healthy();
        assert!(fine.healthy);
        assert!(fine.text().ends_with("healthy\n"));
        let json = serde_json::to_value(&fine).unwrap();
        assert_eq!(json["healthy"], true);
        assert_eq!(json["versions"]["omp"]["version"], "19.4.0");
        let raw = report(
            versions(),
            None,
            Vec::new(),
            ConfigSection::default(),
            Terminal::Raw,
        );
        assert!(!raw.healthy);
        assert!(raw.text().contains("1 problem(s)"));
    }
}
