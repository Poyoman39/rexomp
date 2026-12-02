//! The plugin contract (§16.3): one trait, one method per JSON-RPC call, the same for built-in
//! modules and external processes, so the core routes both the same way.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::manifest::Manifest;

pub mod method {
    pub const INITIALIZE: &str = "initialize";
    pub const SHUTDOWN: &str = "shutdown";
    pub const EXIT: &str = "exit";
    pub const DATA_LIST: &str = "data/list";
    pub const DATA_FETCH: &str = "data/fetch";
    pub const ACTION_LIST: &str = "action/list";
    pub const ACTION_INVOKE: &str = "action/invoke";
    pub const COMMAND_RUN: &str = "command/run";
    pub const COMMAND_OUTPUT: &str = "command/output";
    pub const INIT_COMMANDS: &str = "init/commands";
    pub const INIT_CLEANUP: &str = "init/cleanup";
    pub const PERSONA_LIST: &str = "persona/list";
    pub const SETUP_DETECT: &str = "setup/detect";
    pub const SETUP_RUN: &str = "setup/run";
    pub const WORK_LIST: &str = "work/list";
    pub const WORK_GET: &str = "work/get";
    pub const WORK_SUGGESTION: &str = "work/spawnSuggestion";
    pub const MEMORY_CHANGED: &str = "memory/changed";
    // Plugin → core.
    pub const DATA_INVALIDATE: &str = "data/invalidate";
    pub const WORK_CHANGED: &str = "work/changed";
    pub const INBOX_POST: &str = "inbox/post";
    pub const LOG: &str = "log";
    pub const PROGRESS: &str = "progress";
    pub const MEMORY_READ: &str = "memory/read";
    pub const MEMORY_PROPOSE: &str = "memory/propose";
}

pub const METHOD_NOT_FOUND: i64 = -32601;

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PluginError {
    #[error("{0}: no such plugin")]
    Unknown(String),
    #[error("{0}: not enabled ([plugins] enabled)")]
    Disabled(String),
    #[error("{plugin}: does not contribute {what}")]
    Unsupported { plugin: String, what: String },
    #[error("{plugin}: no answer within {} ms", ms)]
    Timeout { plugin: String, ms: u64 },
    #[error("{plugin}: busy, its earlier calls still run")]
    Busy { plugin: String },
    #[error("{plugin}: crashed{}", detail.as_deref().map(|d| format!(" ({d})")).unwrap_or_default())]
    Crashed {
        plugin: String,
        detail: Option<String>,
    },
    #[error("{plugin}: restarting in {} s after a crash", in_ms.div_ceil(1000))]
    Restarting { plugin: String, in_ms: u64 },
    #[error("{0}: plugin crashed (5 times in 10 min); disabled until the core restarts")]
    Broken(String),
    #[error("{plugin}: {message}")]
    Failed { plugin: String, message: String },
    #[error("{0}")]
    Refused(String),
}

impl PluginError {
    pub fn failed(plugin: &str, message: impl Into<String>) -> PluginError {
        PluginError::Failed {
            plugin: plugin.to_owned(),
            message: message.into(),
        }
    }

    pub fn unsupported(plugin: &str, what: &str) -> PluginError {
        PluginError::Unsupported {
            plugin: plugin.to_owned(),
            what: what.to_owned(),
        }
    }
}

/// Where a plugin runs and what it is handed (`initialize`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub project: String,
    pub root: PathBuf,
    /// The project's state dir; the plugin's own is `plugins/<name>/` in it.
    pub state: PathBuf,
    /// `$XDG_CONFIG_HOME/rexomp`.
    pub config: PathBuf,
    /// Where the project's worktrees go, when known.
    pub worktrees: Option<PathBuf>,
}

impl Context {
    pub fn plugin_state(&self, plugin: &str) -> PathBuf {
        self.state.join("plugins").join(plugin)
    }

    /// `$XDG_CONFIG_HOME/rexomp/projects/<project>/`: the user's project scripts live there.
    pub fn project_config(&self) -> PathBuf {
        self.config.join("projects").join(&self.project)
    }

    pub fn initialize_params(&self, manifest: &Manifest, config: &Value) -> Value {
        use crate::manifest::PathKind;
        let mut paths = serde_json::Map::new();
        for kind in &manifest.permissions.paths {
            let (key, path) = match kind {
                PathKind::Root => ("root", Some(self.root.clone())),
                PathKind::Worktrees => ("worktrees", self.worktrees.clone()),
                PathKind::State => ("state", Some(self.plugin_state(&manifest.name))),
            };
            if let Some(path) = path {
                paths.insert(key.to_owned(), json!(path));
            }
        }
        // The plugin's own state dir is always its to use.
        paths.insert("state".to_owned(), json!(self.plugin_state(&manifest.name)));
        json!({
            "api": rexomp_proto::PLUGIN_API,
            "project": self.project,
            "root": manifest.permissions.paths.contains(&PathKind::Root).then(|| self.root.clone()),
            "paths": paths,
            "config": config,
        })
    }
}

/// What the core does for plugins: notifications fan out, requests are answered here.
pub trait Services: Send + Sync {
    /// `data/invalidate`: dashboards showing the source refetch.
    fn invalidate(&self, plugin: &str, source: &str);
    /// `inbox/post`: a message to the master (`kind: "plugin"`, or `"proposal"`).
    fn post(
        &self,
        plugin: &str,
        kind: PostKind,
        text: &str,
        reference: Option<&str>,
    ) -> Result<(), String>;
    /// `memory/read`, already allowed by the manifest.
    fn memory_read(&self, path: &str) -> Result<String, String>;
    /// `log` and the plugin's other chatter.
    fn log(&self, plugin: &str, level: &str, message: &str);
    /// `work/changed` and `progress`: shown when something listens.
    fn event(&self, plugin: &str, method: &str, params: &Value) {
        let _ = (plugin, method, params);
    }
    /// The deploy source saw production move (`hook/deploy`).
    fn deployed(&self, info: &Value) {
        let _ = info;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostKind {
    Plugin,
    Proposal,
}

/// Services that drop everything: one-shot CLI calls and tests.
pub struct NoServices;

impl Services for NoServices {
    fn invalidate(&self, _: &str, _: &str) {}
    fn post(&self, _: &str, _: PostKind, _: &str, _: Option<&str>) -> Result<(), String> {
        Err("no master inbox here".to_owned())
    }
    fn memory_read(&self, _: &str) -> Result<String, String> {
        Err("memory is not available here".to_owned())
    }
    fn log(&self, _: &str, _: &str, _: &str) {}
}

/// The core, seen from a client: it hosts external plugins once for every dashboard and CLI.
pub trait Route: Send + Sync {
    /// The core's answer, or `None` when no core hosts this plugin right now.
    fn call(
        &self,
        plugin: &str,
        method: &str,
        params: &Value,
        deadline: Duration,
    ) -> Option<Result<Value, PluginError>>;
    /// `command/run` through the core: its exit code and output lines.
    fn command(
        &self,
        plugin: &str,
        name: &str,
        args: &[String],
        tty: bool,
        deadline: Duration,
    ) -> Option<Result<(i32, Vec<String>), PluginError>>;
}

/// A plugin: a built-in module or an external process behind the same calls.
pub trait Plugin: Send + Sync {
    fn manifest(&self) -> &Manifest;
    /// One JSON-RPC call, answered within `deadline`.
    fn call(&self, method: &str, params: Value, deadline: Duration) -> Result<Value, PluginError>;
    /// `command/run`: `out` gets each `command/output` text; returns the exit code.
    fn command(
        &self,
        name: &str,
        args: &[String],
        tty: bool,
        deadline: Duration,
        out: &mut dyn FnMut(&str),
    ) -> Result<i32, PluginError> {
        let _ = (args, tty, deadline, out);
        Err(PluginError::unsupported(
            &self.manifest().name,
            &format!("command {name}"),
        ))
    }
    /// A notification to the plugin (`memory/changed`); never waits.
    fn notify(&self, method: &str, params: Value) {
        let _ = (method, params);
    }
    /// Starts its process now rather than at the first use.
    fn start(&self) -> Result<(), PluginError> {
        Ok(())
    }
    /// Its process, when one runs.
    fn pid(&self) -> Option<u32> {
        None
    }
    fn status(&self) -> Status {
        Status::default()
    }
    /// `shutdown` and `exit`, then the process ends: it has `grace` to answer.
    fn shutdown(&self, grace: Duration) {
        let _ = grace;
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub running: bool,
    pub pid: Option<u32>,
    pub crashes: usize,
    pub broken: bool,
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceSpec {
    pub id: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub shape: Option<String>,
    #[serde(default)]
    pub refresh_every: Option<String>,
    #[serde(default)]
    pub events: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataList {
    #[serde(default)]
    pub sources: Vec<SourceSpec>,
    #[serde(default)]
    pub default_panels: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionSpec {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub confirm: bool,
    #[serde(default)]
    pub destructive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Consent {
    /// The user acted interactively (a key in a dashboard, a TTY).
    Tty,
    /// Confirmed: a dashboard modal or `--yes`.
    Yes,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InitCommand {
    pub label: String,
    pub argv: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Relative to the worktree; the worktree when unset.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Which plugin gave it.
    #[serde(default)]
    pub plugin: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Persona {
    pub name: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupStep {
    pub id: String,
    pub title: String,
    /// `done`, `needed` or `optional`.
    pub state: String,
    #[serde(default)]
    pub detail: Option<String>,
}

/// A pre-hook's answer: go on (with notes), or refuse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Continue {
        notes: Vec<String>,
        amend: Option<Value>,
    },
    Veto {
        reason: String,
        guide: Option<String>,
    },
}

impl Verdict {
    /// `null` or `{notes, amend}` continue; `{veto, guide}` refuses.
    pub fn from_json(value: &Value) -> Verdict {
        if let Some(reason) = value.get("veto").and_then(Value::as_str) {
            return Verdict::Veto {
                reason: reason.to_owned(),
                guide: value
                    .get("guide")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            };
        }
        Verdict::Continue {
            notes: value
                .get("notes")
                .and_then(Value::as_array)
                .map(|notes| {
                    notes
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default(),
            amend: value.get("amend").cloned().filter(|v| !v.is_null()),
        }
    }
}

/// Typed results of the calls, shared by the host and its callers.
pub fn parse<T: for<'de> Deserialize<'de>>(
    plugin: &str,
    what: &str,
    value: Value,
) -> Result<T, PluginError> {
    serde_json::from_value(value)
        .map_err(|e| PluginError::failed(plugin, format!("bad {what} answer: {e}")))
}
