//! Typed views of the merged config, for phases 1–2. Values are validated, so views cannot fail.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use crate::load::{Project, expand};
use crate::tree::{Node, Tree, Value, get};

/// `git.worktree_directory` of Zed's settings: the project's `.zed/settings.json`, then the user's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Zed {
    pub project: Option<String>,
    pub global: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Config {
    tree: Tree,
    project: Option<Project>,
    zed: Zed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub language: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wrap {
    pub delivery: String,
    pub instructions: String,
}

/// omp model roles, used only when the role exists in omp.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Models {
    pub master: String,
    pub rexomp_tab: String,
    pub ask: String,
    /// The setup agent; falls back to omp's default model when omp lacks this role.
    pub setup: String,
    /// The dashboard agent; falls back to omp's default model too.
    pub dashboard: String,
    pub trigger: String,
}

/// Deadlines of §12.1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    pub rex: Duration,
    pub git: Duration,
    pub git_worktree: Duration,
    pub fetch_interactive: Duration,
    pub fetch_background: Duration,
    pub gh: Duration,
    pub omp_config: Duration,
    pub omp_usage: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
    Auto,
    Sibling,
    Zed,
}

/// Where new worktrees go (§7.3), resolved for one project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Placement {
    /// `<parent>/<project>-<slug>`.
    Sibling { parent: PathBuf },
    /// Zed's layout under `directory`: `<directory>/<project>/<branch>/<project>`, without the
    /// first `<project>` when `directory` is inside the root.
    Zed { directory: PathBuf },
}

impl Placement {
    pub fn path(&self, root: &Path, project: &str, slug: &str, branch: &str) -> PathBuf {
        match self {
            Placement::Sibling { parent } => parent.join(format!("{project}-{slug}")),
            Placement::Zed { directory } if directory.starts_with(root) => {
                directory.join(branch).join(project)
            }
            Placement::Zed { directory } => directory.join(project).join(branch).join(project),
        }
    }
}

impl Config {
    pub(crate) fn new(tree: Tree, project: Option<Project>, zed: Zed) -> Config {
        Config { tree, project, zed }
    }

    /// The merged tree, without the `projects` tables.
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn project(&self) -> Option<&Project> {
        self.project.as_ref()
    }

    pub fn zed(&self) -> &Zed {
        &self.zed
    }

    pub fn user(&self) -> User {
        User {
            name: self.string(&["user", "name"]),
            language: self.string(&["user", "language"]),
        }
    }

    pub fn wrap(&self) -> Wrap {
        Wrap {
            delivery: self.string(&["wrap", "delivery"]),
            instructions: self.string(&["wrap", "instructions"]),
        }
    }

    pub fn models(&self) -> Models {
        Models {
            master: self.string(&["models", "master"]),
            rexomp_tab: self.string(&["models", "rexomp_tab"]),
            ask: self.string(&["models", "ask"]),
            setup: self.string(&["models", "setup"]),
            dashboard: self.string(&["models", "dashboard"]),
            trigger: self.string(&["models", "trigger"]),
        }
    }

    pub fn branch_template(&self) -> String {
        self.string(&["spawn", "branch_template"])
    }

    /// `editor.command`; empty when unset (`rexomp_client::editor` finds one).
    pub fn editor(&self) -> String {
        self.string(&["editor", "command"])
    }

    /// `editor.name`: the label shown; empty to derive it from the program.
    pub fn editor_name(&self) -> String {
        self.string(&["editor", "name"])
    }

    /// `update.auto`: whether an interactive launch checks for a new release in the background.
    pub fn auto_update(&self) -> bool {
        !matches!(
            get(&self.tree, &["update", "auto"]),
            Some(Node {
                value: Value::Boolean(false),
                ..
            })
        )
    }

    pub fn ask_enabled(&self) -> bool {
        matches!(
            get(&self.tree, &["ask", "enabled"]),
            Some(Node {
                value: Value::Boolean(true),
                ..
            })
        )
    }

    pub fn timeouts(&self) -> Timeouts {
        let millis = |key| match get(&self.tree, &["timeouts", key]) {
            Some(Node {
                value: Value::Integer(ms),
                ..
            }) => Duration::from_millis(u64::try_from(*ms).unwrap_or_default()),
            _ => Duration::ZERO,
        };
        Timeouts {
            rex: millis("rex_ms"),
            git: millis("git_ms"),
            git_worktree: millis("git_worktree_ms"),
            fetch_interactive: millis("fetch_interactive_ms"),
            fetch_background: millis("fetch_background_ms"),
            gh: millis("gh_ms"),
            omp_config: millis("omp_config_ms"),
            omp_usage: millis("omp_usage_ms"),
        }
    }

    pub fn location(&self) -> Location {
        match self.string(&["worktree", "location"]).as_str() {
            "sibling" => Location::Sibling,
            "zed" => Location::Zed,
            _ => Location::Auto,
        }
    }

    /// `auto` follows Zed only when the project's own Zed settings set a worktree directory;
    /// `worktree.dir` (with `~`, relative to the root) replaces the base directory of either layout.
    pub fn placement(&self, root: &Path, home: Option<&Path>) -> Placement {
        let zed = match self.location() {
            Location::Sibling => None,
            Location::Auto => self.zed.project.clone(),
            Location::Zed => Some(
                self.zed
                    .project
                    .clone()
                    .or_else(|| self.zed.global.clone())
                    .unwrap_or_else(|| "../worktrees".to_owned()),
            ),
        };
        let dir = match get(&self.tree, &["worktree", "dir"]) {
            Some(Node {
                value: Value::String(dir),
                ..
            }) => Some(dir.as_str()),
            _ => None,
        };
        let base = |dir: &str| normalized(&root.join(expand(dir.trim_end_matches('/'), home)));
        match (zed, dir) {
            (Some(_), Some(dir)) => Placement::Zed {
                directory: base(dir),
            },
            (Some(zed), None) => Placement::Zed {
                directory: base(&zed),
            },
            (None, Some(dir)) => Placement::Sibling { parent: base(dir) },
            (None, None) => Placement::Sibling {
                parent: root.parent().unwrap_or(root).to_path_buf(),
            },
        }
    }

    /// `persona.name`; empty for none.
    pub fn persona(&self) -> String {
        self.string(&["persona", "name"])
    }

    /// `plugins.enabled`: only these plugins exist (§16.5).
    pub fn plugins_enabled(&self) -> Vec<String> {
        match get(&self.tree, &["plugins", "enabled"]) {
            Some(Node {
                value: Value::Array(items),
                ..
            }) => items
                .iter()
                .filter_map(|item| match item {
                    Value::String(name) => Some(name.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// `[plugins.<name>]`, the plugin's own settings, as JSON (`null` when unset).
    pub fn plugin_config(&self, name: &str) -> serde_json::Value {
        get(&self.tree, &["plugins", name])
            .map_or(serde_json::Value::Null, |node| node.value.to_json())
    }

    fn string(&self, path: &[&str]) -> String {
        match get(&self.tree, path) {
            Some(Node {
                value: Value::String(text),
                ..
            }) => text.clone(),
            _ => String::new(),
        }
    }
}

/// Resolves `.` and `..` without touching the filesystem.
fn normalized(path: &Path) -> PathBuf {
    path.components()
        .fold(PathBuf::new(), |mut normalized, component| {
            match component {
                Component::ParentDir => {
                    normalized.pop();
                }
                Component::CurDir => {}
                other => normalized.push(other),
            }
            normalized
        })
}
