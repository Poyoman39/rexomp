use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rexomp_client::plugins::ClientPlugins;
use rexomp_client::updates::{self, UpdateFiles};
use rexomp_config::{LayerState, Loaded, Loader, Severity, Sources};
use rexomp_domain::update::{Channel, Receipt};
use rexomp_exec::cmd::{Cmd, Runner, System};
use rexomp_exec::{find_in_path, is_executable};
use rexomp_plugin::catalog::Catalog;
use rexomp_plugin::manifest::Manifest;
use rexomp_proto::rpc::method;
use rexomp_pty::tty::Tty;
use rexomp_rex::RexCli;
use rexomp_rex::resume::Trust;
use rexomp_store::paths::{Project, StateDir};
use serde_json::Value;

use super::{
    ConfigFile, ConfigSection, Doctor, LOG_LINES, Paths, PluginRow, PluginState, Report, Terminal,
    Tool, Update, Versions,
};
use crate::cli::core::CoreSection;
use crate::cli::plugin::PluginCli;
use crate::cli::shared::Shared;
use crate::cli::update::UpdateCli;

/// `omp --version` and `rex version` give up after this.
const TOOL_DEADLINE: Duration = Duration::from_millis(700);
const CONFIG_DEADLINE: Duration = Duration::from_millis(500);
/// Only the end of a log is read.
const LOG_TAIL: u64 = 256 * 1024;

impl Doctor {
    pub(super) fn gather() -> Report {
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
        let (omp, rex, rex_trust, dinoculus, core, plugin_status, receipt, loaded) =
            std::thread::scope(|scope| {
                let omp = scope.spawn(|| Self::omp(&System));
                let rex = scope.spawn(|| Self::rex(&System));
                let rex_trust = scope.spawn(|| {
                    let config = RexCli::new(TOOL_DEADLINE).config().ok()?;
                    Some(config.trust == Trust::On)
                });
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
                    rex_trust.join().ok().flatten(),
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
        let plugins = Self::gather_plugins(
            loaded.as_ref(),
            config_dir.as_deref(),
            dir.as_ref(),
            plugin_status.as_ref(),
        );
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
        let terminal = Self::terminal();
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
        Report {
            healthy: true,
            problems: Vec::new(),
            versions: Versions {
                rexomp: updates::VERSION.to_owned(),
                omp,
                rex,
                dinoculus,
            },
            update,
            core: core.and_then(Result::ok),
            plugins,
            log,
            config: loaded.as_ref().map(Self::config).unwrap_or_default(),
            rex_trust,
            terminal,
            paths,
        }
        .with_problems()
    }

    fn gather_plugins(
        loaded: Option<&Loaded>,
        config_dir: Option<&Path>,
        dir: Option<&StateDir>,
        plugin_status: Option<&Value>,
    ) -> Vec<PluginRow> {
        match (loaded, config_dir) {
            (Some(loaded), Some(config_dir)) => {
                let logs = dir.map(ClientPlugins::logs);
                let path = std::env::var_os("PATH");
                Self::plugins(
                    &ClientPlugins::catalog(config_dir),
                    &loaded.config.plugins_enabled(),
                    plugin_status,
                    &|name| {
                        logs.as_ref()
                            .and_then(|logs| Self::last_line(&logs.join(format!("{name}.log"))))
                    },
                    &|manifest| Self::missing_command(manifest, path.as_deref()),
                )
            }
            _ => Vec::new(),
        }
    }

    fn terminal() -> Terminal {
        let stdin = io::stdin();
        match Tty::raw(std::os::fd::AsFd::as_fd(&stdin)) {
            None => Terminal::Absent,
            Some(true) => Terminal::Raw,
            Some(false) => Terminal::Ok,
        }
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
        let found = if program.contains('/') {
            manifest
                .dir
                .as_ref()
                .is_some_and(|dir| is_executable(&dir.join(program)))
        } else {
            path.is_some_and(|path| find_in_path(program, path).is_some())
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
