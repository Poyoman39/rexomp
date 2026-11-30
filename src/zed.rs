use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Deserialize, Serialize, Clone)]
pub struct Task {
    pub label: Option<String>,
    pub command: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    hooks: Vec<String>,
    pub allow_concurrent_runs: Option<bool>,
    pub reveal: Option<String>,
    pub hide: Option<String>,
}

fn single(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn double(text: &str) -> String {
    format!(
        "\"{}\"",
        text.replace('\\', r"\\")
            .replace('"', "\\\"")
            .replace('`', "\\`")
    )
}

impl Task {
    pub fn new(label: &str, command: String) -> Task {
        Task {
            label: Some(label.to_owned()),
            command,
            args: Vec::new(),
            cwd: None,
            env: BTreeMap::new(),
            hooks: Vec::new(),
            allow_concurrent_runs: None,
            reveal: Some("never".to_owned()),
            hide: None,
        }
    }

    pub fn name(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.command)
    }

    fn is_init(&self) -> bool {
        self.hooks.iter().any(|hook| hook == "create_worktree")
    }

    pub fn shell(&self) -> String {
        let exports = self
            .env
            .iter()
            .map(|(name, value)| format!("export {name}={} && ", double(value)))
            .collect::<String>();
        let args = self
            .args
            .iter()
            .map(|arg| format!(" {}", double(arg)))
            .collect::<String>();
        format!(
            "(cd {} && {exports}{}{args})",
            double(self.cwd.as_deref().unwrap_or("$ZED_WORKTREE_ROOT")),
            self.command
        )
    }
}

pub fn exports(main: &Path, worktree: &str) -> String {
    let main = single(&main.to_string_lossy());
    let worktree = single(worktree);
    format!(
        "export ZED_MAIN_GIT_WORKTREE={main} ZED_WORKTREE_ROOT={worktree} REXOMP_MAIN_WORKTREE={main} REXOMP_WORKTREE_ROOT={worktree}"
    )
}

pub fn echo(text: &str) -> String {
    format!("echo {}", single(text))
}

fn read(path: &Path) -> Result<Vec<Task>> {
    Ok(json5::from_str::<Vec<Task>>(
        &fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?,
    )
    .map_err(|error| format!("{}: {error}", path.display()))?)
}

pub fn init_tasks(path: &Path) -> Result<Vec<Task>> {
    Ok(read(path)?.into_iter().filter(Task::is_init).collect())
}

pub fn tasks(path: &Path) -> Result<Vec<Task>> {
    Ok(read(path)?
        .into_iter()
        .filter(|task| !task.is_init())
        .collect())
}

#[derive(Deserialize)]
struct Settings {
    git: Option<GitSettings>,
}

#[derive(Deserialize)]
struct GitSettings {
    worktree_directory: Option<String>,
}

fn setting(path: &Path) -> Option<String> {
    json5::from_str::<Settings>(&fs::read_to_string(path).ok()?)
        .ok()?
        .git?
        .worktree_directory
}

fn normalized(path: &Path) -> PathBuf {
    path.components()
        .fold(PathBuf::new(), |normalized, component| match component {
            Component::ParentDir => normalized
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or(normalized),
            Component::CurDir => normalized,
            other => normalized.join(other),
        })
}

pub fn worktree_path(main: &Path, project: &str, branch: &str) -> PathBuf {
    let directory = setting(&main.join(".zed").join("settings.json"))
        .or_else(|| {
            setting(
                &env::home_dir()?
                    .join(".config")
                    .join("zed")
                    .join("settings.json"),
            )
        })
        .unwrap_or_else(|| "../worktrees".to_owned());
    let base = normalized(&main.join(directory.trim_end_matches('/')));
    let base = if base.starts_with(main) {
        base
    } else {
        base.join(project)
    };
    base.join(branch).join(project)
}
