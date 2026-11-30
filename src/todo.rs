use serde::Deserialize;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct Line {
    message: Option<Message>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    role: Option<String>,
    tool_name: Option<String>,
    details: Option<Details>,
}

#[derive(Deserialize)]
struct Details {
    #[serde(default)]
    phases: Vec<Phase>,
}

#[derive(Deserialize)]
struct Phase {
    #[serde(default)]
    tasks: Vec<Item>,
}

#[derive(Deserialize)]
pub struct Item {
    pub content: String,
    pub status: String,
}

fn sessions(worktree: &Path) -> Option<PathBuf> {
    let home = env::home_dir()?;
    let name = worktree.strip_prefix(&home).map_or_else(
        |_| {
            format!(
                "--{}--",
                worktree
                    .to_string_lossy()
                    .trim_start_matches('/')
                    .replace('/', "-")
            )
        },
        |relative| format!("-{}", relative.to_string_lossy().replace('/', "-")),
    );
    Some(home.join(".omp").join("agent").join("sessions").join(name))
}

pub fn latest(worktree: &Path) -> Option<Vec<Item>> {
    let newest = fs::read_dir(sessions(worktree)?)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .max()?;
    fs::read_to_string(newest)
        .ok()?
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Line>(line).ok()?.message)
        .find(|message| {
            message.role.as_deref() == Some("toolResult")
                && message.tool_name.as_deref() == Some("todo")
                && message.details.is_some()
        })?
        .details
        .map(|details| {
            details
                .phases
                .into_iter()
                .flat_map(|phase| phase.tasks)
                .collect()
        })
}
