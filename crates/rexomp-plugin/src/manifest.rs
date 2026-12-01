//! `plugin.toml` (§16.2): what a plugin is, what it contributes and what it is handed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rexomp_proto::PLUGIN_API;
use serde::{Deserialize, Serialize};

/// No plugin call may wait longer than this, whatever its manifest says (P1).
pub const TIMEOUT_CAP_MS: u64 = 30_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub api: u32,
    #[serde(default)]
    pub description: String,
    /// argv run in the plugin's directory; empty for built-ins and persona-only plugins.
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub contributes: Vec<Contribution>,
    #[serde(default)]
    pub hooks: Vec<Hook>,
    /// Hooks whose failure refuses instead of being skipped (`pre_spawn`, `pre_wrap` only).
    #[serde(default)]
    pub required_hooks: Vec<Hook>,
    #[serde(default)]
    pub timeouts: Timeouts,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub commands: Vec<CommandSpec>,
    #[serde(default)]
    pub omp_commands: Vec<OmpCommand>,
    #[serde(default)]
    pub settings: Vec<SettingSpec>,
    /// Where `plugin.toml` was found; `None` for built-ins.
    #[serde(skip)]
    pub dir: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Contribution {
    Data,
    Work,
    Action,
    Command,
    OmpCommand,
    Hook,
    Init,
    Persona,
    Setup,
    Memory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hook {
    PreSpawn,
    PostSpawn,
    PreWrap,
    PostWrap,
    MasterStart,
    Deploy,
}

impl Hook {
    pub const ALL: [Hook; 6] = [
        Hook::PreSpawn,
        Hook::PostSpawn,
        Hook::PreWrap,
        Hook::PostWrap,
        Hook::MasterStart,
        Hook::Deploy,
    ];

    pub fn method(self) -> &'static str {
        match self {
            Hook::PreSpawn => "hook/preSpawn",
            Hook::PostSpawn => "hook/postSpawn",
            Hook::PreWrap => "hook/preWrap",
            Hook::PostWrap => "hook/postWrap",
            Hook::MasterStart => "hook/masterStart",
            Hook::Deploy => "hook/deploy",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Hook::PreSpawn => "pre_spawn",
            Hook::PostSpawn => "post_spawn",
            Hook::PreWrap => "pre_wrap",
            Hook::PostWrap => "post_wrap",
            Hook::MasterStart => "master_start",
            Hook::Deploy => "deploy",
        }
    }

    /// §16.4: what each point may wait, whatever the manifest says.
    pub fn deadline(self) -> Duration {
        Duration::from_secs(match self {
            Hook::PreSpawn => 2,
            Hook::PreWrap => 5,
            Hook::PostSpawn | Hook::PostWrap | Hook::MasterStart | Hook::Deploy => 10,
        })
    }

    /// Pre-hooks may veto; the others are best effort.
    pub fn is_pre(self) -> bool {
        matches!(self, Hook::PreSpawn | Hook::PreWrap)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Timeouts {
    pub initialize: u64,
    pub call: u64,
    pub render: u64,
}

impl Default for Timeouts {
    fn default() -> Timeouts {
        Timeouts {
            initialize: 2000,
            call: 2000,
            render: 5000,
        }
    }
}

impl Timeouts {
    pub fn initialize(&self) -> Duration {
        Duration::from_millis(self.initialize)
    }

    pub fn call(&self) -> Duration {
        Duration::from_millis(self.call)
    }

    pub fn render(&self) -> Duration {
        Duration::from_millis(self.render)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryAccess {
    #[default]
    None,
    Read,
    Propose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathKind {
    Root,
    Worktrees,
    State,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Permissions {
    /// Environment variables passed on top of `PATH HOME LANG TERM`.
    pub env: Vec<String>,
    pub memory: MemoryAccess,
    pub paths: Vec<PathKind>,
    /// Actions need the user's consent: a confirmed dashboard key, a TTY or `--yes`.
    pub confirm_actions: bool,
}

impl Default for Permissions {
    fn default() -> Permissions {
        Permissions {
            env: Vec::new(),
            memory: MemoryAccess::None,
            paths: vec![PathKind::Root],
            confirm_actions: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandSpec {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OmpCommand {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub template: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingSpec {
    pub key: String,
    pub kind: SettingKind,
    pub since: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingKind {
    Bool,
    Str,
}

impl OmpCommand {
    /// `/rx-<plugin>-<name>`: every rexomp command has the `rx-` prefix.
    pub fn slash_name(plugin: &str, name: &str) -> String {
        format!("rx-{plugin}-{name}")
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ManifestError {
    #[error("{0}: cannot be read: {1}")]
    Read(PathBuf, String),
    #[error("{0}: {1}")]
    Invalid(PathBuf, String),
    #[error("{path}: plugin API {found}, this rexomp speaks {PLUGIN_API}")]
    Api { path: PathBuf, found: u32 },
}

impl Manifest {
    pub fn read(file: &Path) -> Result<Manifest, ManifestError> {
        let text = std::fs::read_to_string(file)
            .map_err(|e| ManifestError::Read(file.to_owned(), e.to_string()))?;
        let mut manifest = Self::parse(&text)
            .map_err(|message| ManifestError::Invalid(file.to_owned(), message))?;
        if manifest.api != PLUGIN_API {
            return Err(ManifestError::Api {
                path: file.to_owned(),
                found: manifest.api,
            });
        }
        manifest.dir = file.parent().map(Path::to_path_buf);
        if let Some(dir) = &manifest.dir
            && dir.file_name().and_then(|n| n.to_str()) != Some(manifest.name.as_str())
        {
            return Err(ManifestError::Invalid(
                file.to_owned(),
                format!(
                    "name \"{}\" must match its directory {}",
                    manifest.name,
                    dir.display()
                ),
            ));
        }
        Ok(manifest)
    }

    /// Parses and checks everything but the API major and the directory.
    pub fn parse(text: &str) -> Result<Manifest, String> {
        let manifest: Manifest = toml::from_str(text).map_err(|e| e.message().to_owned())?;
        manifest.check()?;
        Ok(manifest)
    }

    fn check(&self) -> Result<(), String> {
        if !Self::is_name(&self.name) {
            return Err(format!("name \"{}\": use a-z, 0-9 and -", self.name));
        }
        for (what, ms) in [
            ("initialize", self.timeouts.initialize),
            ("call", self.timeouts.call),
            ("render", self.timeouts.render),
        ] {
            if ms == 0 || ms > TIMEOUT_CAP_MS {
                return Err(format!(
                    "timeouts.{what}: {ms} ms, expected 1 to {TIMEOUT_CAP_MS}"
                ));
            }
        }
        if !self.hooks.is_empty() && !self.contributes(Contribution::Hook) {
            return Err("hooks need `hook` in contributes".to_owned());
        }
        for hook in &self.required_hooks {
            if !hook.is_pre() {
                return Err(format!(
                    "required_hooks: only pre_spawn and pre_wrap can refuse, not {}",
                    hook.name()
                ));
            }
            if !self.hooks.contains(hook) {
                return Err(format!("required_hooks: {} is not in hooks", hook.name()));
            }
        }
        let mut names: Vec<&str> = Vec::new();
        for name in self.commands.iter().map(|c| c.name.as_str()) {
            if !Self::is_name(name) || names.contains(&name) {
                return Err(format!("commands: \"{name}\" is not a unique a-z0-9- name"));
            }
            names.push(name);
        }
        names.clear();
        for name in self.omp_commands.iter().map(|c| c.name.as_str()) {
            if !Self::is_name(name) || names.contains(&name) {
                return Err(format!(
                    "omp_commands: \"{name}\" is not a unique a-z0-9- name"
                ));
            }
            names.push(name);
        }
        let needs_process = self.contributes.iter().any(|c| {
            !matches!(
                c,
                Contribution::Persona | Contribution::OmpCommand | Contribution::Command
            )
        }) || !self.commands.is_empty();
        if needs_process && self.command.is_empty() && !self.builtin() {
            return Err("command: needed to run what this plugin contributes".to_owned());
        }
        Ok(())
    }

    fn builtin(&self) -> bool {
        crate::builtin::NAMES.contains(&self.name.as_str())
    }

    pub fn contributes(&self, what: Contribution) -> bool {
        self.contributes.contains(&what)
    }

    /// Whether this plugin starts with the core: hooks and sources are wanted before any use.
    pub fn eager(&self) -> bool {
        self.contributes(Contribution::Hook) || self.contributes(Contribution::Data)
    }

    pub fn is_name(name: &str) -> bool {
        !name.is_empty()
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEPLOY_PANEL: &str = r#"
name = "deploy-panel"
version = "0.1.0"
api = 1
description = "Next deploy panel"
command = ["python3", "plugin.py"]
contributes = ["data", "action", "command", "omp_command"]
[timeouts]
initialize = 2000
call = 2000
render = 5000
[permissions]
env = ["DEPLOY_TOKEN"]
memory = "none"
paths = ["root"]
confirm_actions = true
[[commands]]
name = "refresh"
description = "Refresh the deploy panel"
[[omp_commands]]
name = "deploy-status"
description = "Summarize the next deploy"
template = "Run `rexomp deploy-panel status` and summarize it in 3 lines."
"#;

    #[test]
    fn the_architecture_example_parses() {
        let manifest = Manifest::parse(DEPLOY_PANEL).unwrap();
        assert_eq!(manifest.name, "deploy-panel");
        assert!(manifest.contributes(Contribution::Data) && manifest.eager());
        assert_eq!(manifest.permissions.env, ["DEPLOY_TOKEN"]);
        assert_eq!(
            OmpCommand::slash_name(&manifest.name, &manifest.omp_commands[0].name),
            "rx-deploy-panel-deploy-status"
        );
    }

    #[test]
    fn bad_manifests_say_why() {
        let cases = [
            (DEPLOY_PANEL.replace("deploy-panel\"", "Deploy\""), "name \"Deploy\""),
            (
                DEPLOY_PANEL.replace("render = 5000", "render = 45000"),
                "timeouts.render: 45000 ms",
            ),
            (
                DEPLOY_PANEL.replace("[timeouts]", "hooks = [\"pre_wrap\"]\n[timeouts]"),
                "hooks need `hook`",
            ),
            (
                DEPLOY_PANEL.replace(
                    "[timeouts]",
                    "contributes = [\"hook\"]\nhooks = [\"post_wrap\"]\nrequired_hooks = [\"post_wrap\"]\n[timeouts]",
                ),
                "duplicate key",
            ),
            (
                DEPLOY_PANEL.replace("[timeouts]", "colour = 1\n[timeouts]"),
                "unknown field `colour`",
            ),
            (
                DEPLOY_PANEL.replace("command = [\"python3\", \"plugin.py\"]\n", ""),
                "command: needed",
            ),
        ];
        for (text, needle) in cases {
            let error = Manifest::parse(&text).unwrap_err();
            assert!(error.contains(needle), "{needle}: {error}");
        }
        let required_post = DEPLOY_PANEL
            .replace(
                "[\"data\", \"action\", \"command\", \"omp_command\"]",
                "[\"hook\"]",
            )
            .replace(
                "[timeouts]",
                "hooks = [\"post_wrap\"]\nrequired_hooks = [\"post_wrap\"]\n[timeouts]",
            );
        assert!(
            Manifest::parse(&required_post)
                .unwrap_err()
                .contains("only pre_spawn and pre_wrap")
        );
    }

    #[test]
    fn another_api_major_is_refused_and_the_name_must_match_the_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("deploy-panel");
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("plugin.toml");
        std::fs::write(&file, DEPLOY_PANEL.replace("api = 1", "api = 2")).unwrap();
        assert!(matches!(
            Manifest::read(&file),
            Err(ManifestError::Api { found: 2, .. })
        ));
        std::fs::write(&file, DEPLOY_PANEL).unwrap();
        assert_eq!(
            Manifest::read(&file).unwrap().dir.as_deref(),
            Some(dir.as_path())
        );
        let other = tmp.path().join("other");
        std::fs::create_dir(&other).unwrap();
        std::fs::write(other.join("plugin.toml"), DEPLOY_PANEL).unwrap();
        assert!(Manifest::read(&other.join("plugin.toml")).is_err());
    }
}
