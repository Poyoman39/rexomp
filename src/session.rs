use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::iter;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum State {
    Working,
    Waiting,
    Finished,
}

pub enum Entry {
    Text(String),
    Tool(String),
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
    tool_name: Option<String>,
    details: Option<Details>,
    #[serde(default)]
    content: Vec<Content>,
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

#[derive(Deserialize)]
struct Content {
    #[serde(rename = "type")]
    kind: Option<String>,
    name: Option<String>,
    arguments: Option<Arguments>,
    text: Option<String>,
}

#[derive(Deserialize)]
struct Arguments {
    command: Option<String>,
    path: Option<String>,
    i: Option<String>,
    content: Option<String>,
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

fn read_text(worktree: &Path) -> Option<String> {
    fs::read_to_string(get_newest(worktree)?).ok()
}

fn parse_messages(text: &str) -> impl Iterator<Item = Message> + '_ {
    text.lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Line>(line).ok()?.message)
}

pub fn parse_entries(line: &str) -> Vec<Entry> {
    serde_json::from_str::<Line>(line)
        .ok()
        .and_then(|line| line.message)
        .filter(|message| message.role.as_deref() == Some("assistant"))
        .map(|message| {
            message
                .content
                .into_iter()
                .filter_map(|content| match content.kind.as_deref() {
                    Some("text") => content.text.map(Entry::Text),
                    Some("toolCall") => Some(Entry::Tool(
                        [
                            content.name,
                            content.arguments.and_then(|arguments| arguments.i),
                        ]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" "),
                    )),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn has_report(message: &Message, report: &str) -> bool {
    message.content.iter().any(|content| {
        content.kind.as_deref() == Some("toolCall")
            && content.arguments.as_ref().is_some_and(|arguments| {
                arguments
                    .command
                    .as_deref()
                    .is_some_and(|command| command.contains(report))
                    || (content.name.as_deref() == Some("write")
                        && arguments
                            .path
                            .as_deref()
                            .is_some_and(|path| path.starts_with("agent://")))
            })
    })
}

pub fn read_state(worktree: &Path) -> Option<State> {
    let text = read_text(worktree)?;
    let mut messages = parse_messages(&text);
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

fn is_asking(message: &Message) -> bool {
    message.role.as_deref() == Some("assistant")
        && message.stop_reason.as_deref() == Some("toolUse")
        && message.content.iter().any(|content| {
            content.kind.as_deref() == Some("toolCall") && content.name.as_deref() == Some("ask")
        })
}

pub fn read_waiting_since(worktree: &Path) -> Option<SystemTime> {
    let path = get_newest(worktree)?;
    let asking = parse_messages(&fs::read_to_string(&path).ok()?)
        .next()
        .is_some_and(|message| is_asking(&message));
    (asking || matches!(read_state(worktree), Some(State::Waiting)))
        .then(|| fs::metadata(&path).ok()?.modified().ok())
        .flatten()
}

pub fn read_todo(worktree: &Path) -> Option<Vec<Item>> {
    let text = read_text(worktree)?;
    parse_messages(&text)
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

pub fn read_screenshots(worktree: &Path) -> Vec<PathBuf> {
    read_text(worktree)
        .and_then(|text| {
            parse_messages(&text)
                .filter(|message| message.role.as_deref() == Some("assistant"))
                .flat_map(|message| message.content.into_iter().rev())
                .filter(|content| {
                    content.kind.as_deref() == Some("toolCall")
                        && content.name.as_deref() == Some("write")
                })
                .filter_map(|content| content.arguments)
                .find(|arguments| {
                    arguments
                        .path
                        .as_deref()
                        .is_some_and(|path| path.starts_with("agent://"))
                })?
                .content
        })
        .map(|report| {
            report
                .split_whitespace()
                .map(|word| {
                    word.trim_matches(|character: char| {
                        !character.is_alphanumeric() && character != '/'
                    })
                })
                .filter(|word| {
                    [".png", ".jpg", ".jpeg"]
                        .iter()
                        .any(|extension| word.to_lowercase().ends_with(extension))
                })
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cost {
    #[serde(default)]
    total: f64,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Counts {
    #[serde(default)]
    total_tokens: u64,
    #[serde(default)]
    cost: Cost,
}

#[derive(Deserialize)]
struct UsageMessage {
    usage: Option<Counts>,
}

#[derive(Deserialize)]
struct UsageLine {
    usage: Option<Counts>,
    message: Option<UsageMessage>,
}

pub struct Usage {
    pub tokens: u64,
    pub cost: f64,
}

fn read_counts(path: &Path) -> Vec<Counts> {
    fs::read_to_string(path)
        .map(|text| {
            text.lines()
                .filter_map(|line| serde_json::from_str::<UsageLine>(line).ok())
                .filter_map(|line| {
                    line.usage
                        .or(line.message.and_then(|message| message.usage))
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn read_usage(worktree: &Path) -> Option<Usage> {
    let newest = get_newest(worktree)?;
    let subagents = fs::read_dir(newest.with_extension(""))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "jsonl")
        });
    let counts: Vec<Counts> = iter::once(newest)
        .chain(subagents)
        .flat_map(|path| read_counts(&path))
        .collect();
    let usage = Usage {
        tokens: counts.iter().map(|counts| counts.total_tokens).sum(),
        cost: counts.iter().map(|counts| counts.cost.total).sum(),
    };
    (usage.tokens > 0).then_some(usage)
}

pub fn to_usage_text(usage: &Usage) -> String {
    let tokens = match usage.tokens {
        tokens if tokens >= 1_000_000 => format!("{:.1}M", tokens as f64 / 1_000_000.0),
        tokens if tokens >= 1_000 => format!("{:.1}k", tokens as f64 / 1_000.0),
        tokens => tokens.to_string(),
    };
    format!("{tokens} tokens · ${:.2}", usage.cost)
}
