use crate::Result;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Deserialize)]
pub struct Task {
    pub label: Option<String>,
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    hooks: Vec<String>,
    pub hide: Option<String>,
}

pub fn init_tasks(path: &Path) -> Result<Vec<Task>> {
    Ok(json5::from_str::<Vec<Task>>(
        &fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?,
    )
    .map_err(|error| format!("{}: {error}", path.display()))?
    .into_iter()
    .filter(|task| task.hooks.iter().any(|hook| hook == "create_worktree"))
    .collect())
}
