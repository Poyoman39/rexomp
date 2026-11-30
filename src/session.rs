use serde::Deserialize;
use std::env;
use std::fs;
use std::iter;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
pub enum State {
    Working,
    Waiting,
    Finished,
}

#[derive(Deserialize)]
struct Line {
    message: Option<Message>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    role: Option<String>,
    stop_reason: Option<String>,
    #[serde(default)]
    content: Vec<Content>,
}

#[derive(Deserialize)]
struct Content {
    #[serde(rename = "type")]
    kind: Option<String>,
    arguments: Option<Arguments>,
}

#[derive(Deserialize)]
struct Arguments {
    command: Option<String>,
}

fn get_dir(worktree: &Path) -> Option<PathBuf> {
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

pub fn get_newest(worktree: &Path) -> Option<PathBuf> {
    fs::read_dir(get_dir(worktree)?)
        .ok()?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        })
        .max()
}

fn has_report(message: &Message, report: &str) -> bool {
    message.content.iter().any(|content| {
        content.kind.as_deref() == Some("toolCall")
            && content
                .arguments
                .as_ref()
                .and_then(|arguments| arguments.command.as_deref())
                .is_some_and(|command| command.contains(report))
    })
}

pub fn read_state(worktree: &Path) -> Option<State> {
    let text = fs::read_to_string(get_newest(worktree)?).ok()?;
    let mut messages = text
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Line>(line).ok()?.message);
    let last = messages.next()?;
    let idle =
        last.role.as_deref() == Some("assistant") && last.stop_reason.as_deref() != Some("toolUse");
    if !idle {
        return Some(State::Working);
    }
    let exe = env::current_exe().ok()?;
    let report = format!("{} report", exe.file_name()?.to_string_lossy());
    let finished = iter::once(last)
        .chain(messages)
        .take_while(|message| message.role.as_deref() != Some("user"))
        .any(|message| {
            message.role.as_deref() == Some("assistant") && has_report(&message, &report)
        });
    Some(if finished {
        State::Finished
    } else {
        State::Waiting
    })
}
