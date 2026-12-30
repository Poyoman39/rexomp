use std::collections::HashSet;
use std::fs;
use std::path::Path;

use rexomp_agent::claude::{Claude, IMAGE_EXTENSIONS};
use rexomp_agent::{AgentKind, TranscriptEntry};
use rexomp_tui::data::SourceData;
use serde_json::{Value, json};

use super::cache::Tails;
use super::host::DashHost;

impl DashHost {
    /// Codex names its model and counts its tokens on this line type only; the other lines that
    /// speak of them are many, and long.
    const CODEX_USAGE: &str = r#""token_usage_record""#;
    /// agy's model, tokens and replies are all on this line type.
    const AGY_REPLY: &str = r#""PLANNER_RESPONSE""#;

    /// The model of the last assistant message (else the last `model_change`) in the tail of the
    /// agent's transcript.
    pub(super) fn transcript_model(&self, agent: AgentKind, path: &str) -> Option<String> {
        let (assistant, change) = self.models.scan(Path::new(path), |seen, line| {
            if !line.contains(match agent {
                AgentKind::Codex => Self::CODEX_USAGE,
                AgentKind::Agy => Self::AGY_REPLY,
                _ => "model",
            }) {
                return;
            }
            Self::transcript_entries(agent, line)
                .into_iter()
                .for_each(|entry| match entry {
                    TranscriptEntry::Model(model) => seen.0 = Some(model),
                    TranscriptEntry::ModelChange(model) => seen.1 = Some(model),
                    _ => {}
                });
        })?;
        assistant.or(change)
    }

    /// The last effort the transcript names; agy's names none.
    pub(super) fn transcript_effort(&self, agent: AgentKind, path: &str) -> Option<String> {
        self.efforts
            .scan(Path::new(path), |seen, line| {
                if !line.contains(match agent {
                    AgentKind::Omp => r#""thinking_level_change""#,
                    AgentKind::Codex => r#""turn_context""#,
                    AgentKind::Claude => r#""effort""#,
                    AgentKind::Agy => return,
                }) {
                    return;
                }
                Self::transcript_entries(agent, line)
                    .into_iter()
                    .for_each(|entry| {
                        if let TranscriptEntry::Effort(effort) = entry {
                            *seen = Some(effort);
                        }
                    });
            })
            .flatten()
    }

    /// The agent's `todo` list (its report, else the transcript's last `todo` result), with its
    /// completed/total count.
    pub(super) fn todo(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let agent = AgentKind::recorded(rexomp_tab.agent.as_deref()).ok();
        let block = rexomp_tab.block.clone().unwrap_or_default();
        let status = self.agent_status();
        let report = status.report(&block);
        let transcript = report
            .and_then(|r| r.transcript.clone())
            .or_else(|| rexomp_tab.session_file.clone());
        let todo = report
            .and_then(|r| r.todo.clone())
            .filter(|todo| !todo.is_null())
            .or_else(|| {
                transcript
                    .as_deref()
                    .and_then(|path| self.transcript_todo(agent?, path))
            })
            .unwrap_or(Value::Null);
        let mut items = Vec::new();
        Self::tasks(&todo, None, &mut items);
        let total = items.len();
        let done = items
            .iter()
            .filter(|item| item["status"] == "completed")
            .count();
        let mut data = Self::records(items);
        if total > 0 {
            data.meta.insert(
                "progress".to_owned(),
                Value::String(format!("{done}/{total}")),
            );
        }
        Ok(data)
    }

    fn transcript_todo(&self, agent: AgentKind, path: &str) -> Option<Value> {
        self.todos
            .scan(Path::new(path), |seen, line| {
                if !line.contains(match agent {
                    AgentKind::Agy => r#""update_steps""#,
                    _ => "todo",
                }) {
                    return;
                }
                Self::transcript_entries(agent, line)
                    .into_iter()
                    .for_each(|entry| {
                        if let TranscriptEntry::Todo(todo) = entry {
                            *seen = Some(todo);
                        }
                    });
            })
            .flatten()
    }

    fn transcript_entries(agent: AgentKind, line: &str) -> Vec<TranscriptEntry> {
        serde_json::from_str::<Value>(line)
            .map(|entry| agent.agent().transcript_entries(&entry))
            .unwrap_or_default()
    }

    /// Tokens and dollars of a transcript and its subagents' (`<session>/*.jsonl`), read
    /// incrementally.
    pub(super) fn usage_of(&self, agent: AgentKind, main: &Path) -> Option<(u64, f64)> {
        let subagents = fs::read_dir(main.with_extension(""))
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|e| e == "jsonl"));
        let (tokens, cost) = std::iter::once(main.to_path_buf())
            .chain(subagents)
            .filter_map(|path| {
                self.usage.scan(&path, |seen, line| {
                    if !line.contains(match agent {
                        AgentKind::Codex => Self::CODEX_USAGE,
                        AgentKind::Agy => Self::AGY_REPLY,
                        _ => "usage",
                    }) {
                        return;
                    }
                    Self::transcript_entries(agent, line)
                        .into_iter()
                        .for_each(|entry| {
                            if let TranscriptEntry::Usage {
                                tokens,
                                cost,
                                message,
                            } = entry
                                && (message.is_none() || message != seen.2)
                            {
                                seen.0 += tokens;
                                seen.1 += cost;
                                seen.2 = message;
                            }
                        });
                })
            })
            .fold((0u64, 0f64), |(tokens, cost), seen| {
                (tokens + seen.0, cost + seen.1)
            });
        (tokens > 0).then_some((tokens, cost))
    }

    pub(super) fn tokens_text(tokens: u64) -> String {
        match tokens {
            t if t >= 1_000_000 => format!("{:.1}M", t as f64 / 1_000_000.0),
            t if t >= 1_000 => format!("{:.1}k", t as f64 / 1_000.0),
            t => t.to_string(),
        }
    }

    pub(super) fn usage_text(tokens: u64, cost: f64) -> String {
        format!("{} tokens · ${cost:.2}", Self::tokens_text(tokens))
    }

    pub(super) fn tasks(value: &Value, list: Option<&str>, out: &mut Vec<Value>) {
        // omp's todo details: the phases hold the list; `completedTasks` only repeats a delta.
        if let Some(phases) = value.get("phases") {
            let tasks: Vec<Value> = phases
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|phase| phase["tasks"].as_array().cloned().unwrap_or_default())
                .collect();
            return Self::tasks(&Value::Array(tasks), list, out);
        }
        match value {
            Value::Array(items) => items.iter().for_each(|item| Self::tasks(item, list, out)),
            Value::Object(map) if map.contains_key("content") => {
                let status = map
                    .get("status")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| list.map(|l| l.trim_end_matches("Tasks").to_owned()))
                    .unwrap_or_else(|| "pending".to_owned());
                let mark = match status.as_str() {
                    "completed" => "✔",
                    "in_progress" | "current" => "▶",
                    "abandoned" => "✗",
                    _ => "○",
                };
                out.push(json!({"content": map["content"], "status": status, "mark": mark}));
            }
            Value::Object(map) => map
                .iter()
                .for_each(|(key, item)| Self::tasks(item, Some(key), out)),
            _ => {}
        }
    }

    /// Image paths in the agent's last report: omp's `write agent://…`, the others' last reply
    /// naming an image.
    pub(super) fn screenshots(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let (Ok(agent), Some(path)) = (
            AgentKind::recorded(rexomp_tab.agent.as_deref()),
            rexomp_tab.session_file.as_deref(),
        ) else {
            return Ok(SourceData::default());
        };
        fs::metadata(path).map_err(|e| e.to_string())?;
        Ok(Self::records(Self::report_images(
            &self.reports,
            agent,
            Path::new(path),
        )))
    }

    pub(super) fn report_images(
        reports: &Tails<Option<String>>,
        agent: AgentKind,
        path: &Path,
    ) -> Vec<Value> {
        let report = reports
            .scan(path, |seen, line| {
                if !Self::may_report(agent, line) {
                    return;
                }
                Self::transcript_entries(agent, line)
                    .into_iter()
                    .for_each(|entry| {
                        if let TranscriptEntry::Report(report) = entry {
                            *seen = Some(report);
                        }
                    });
            })
            .flatten()
            .unwrap_or_default();
        let paths: Vec<&str> = match agent {
            AgentKind::Claude | AgentKind::Codex | AgentKind::Agy => {
                // A reply may give a path and link it too.
                let mut seen = HashSet::new();
                Claude::image_paths(&report)
                    .filter(|path| seen.insert(*path))
                    .collect()
            }
            _ => report
                .split_whitespace()
                .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '/'))
                .filter(|w| {
                    let w = w.to_lowercase();
                    IMAGE_EXTENSIONS.iter().any(|e| w.ends_with(e))
                })
                .collect(),
        };
        paths
            .into_iter()
            .map(|path| {
                let name = Path::new(path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                json!({"path": path, "name": name})
            })
            .collect()
    }

    /// Whether a line is worth parsing for a report.
    fn may_report(agent: AgentKind, line: &str) -> bool {
        let reply = match agent {
            AgentKind::Claude => r#""assistant""#,
            AgentKind::Codex => r#""AgentMessage""#,
            AgentKind::Agy => Self::AGY_REPLY,
            _ => return line.contains("agent://"),
        };
        line.contains(reply)
            && line.match_indices('.').any(|(at, _)| {
                IMAGE_EXTENSIONS.iter().any(|e| {
                    line.get(at..at + e.len())
                        .is_some_and(|found| found.eq_ignore_ascii_case(e))
                })
            })
    }
}
