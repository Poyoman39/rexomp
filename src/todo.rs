use crate::session;
use serde::Deserialize;
use std::fs;
use std::path::Path;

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

pub fn latest(worktree: &Path) -> Option<Vec<Item>> {
    fs::read_to_string(session::get_newest(worktree)?)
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
