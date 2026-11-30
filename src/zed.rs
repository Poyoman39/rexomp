use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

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
