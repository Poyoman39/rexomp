use std::fs;
use std::path::Path;

use rexomp_tui::data::SourceData;
use serde_json::{Value, json};

use super::host::DashHost;

impl DashHost {
    /// The model of the last assistant message (else the last `model_change`) in the tail of the
    /// agent's transcript, as eclips reads it.
    pub(super) fn transcript_model(&self, path: &str) -> Option<String> {
        let (assistant, change) = self.models.scan(Path::new(path), |seen, line| {
            if !line.contains("model") {
                return;
            }
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                return;
            };
            if entry["message"]["role"] == "assistant"
                && let Some(model) = entry["message"]["model"].as_str()
            {
                seen.0 = Some(model.to_owned());
            } else if entry["type"] == "model_change"
                && let Some(model) = entry["model"].as_str()
            {
                seen.1 = Some(model.to_owned());
            }
        })?;
        assistant.or(change)
    }

    /// The agent's `todo` list (its report, else the transcript's last `todo` result), with its
    /// completed/total count.
    pub(super) fn todo(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let block = rexomp_tab.block.clone().unwrap_or_default();
        let status = self.agent_status();
        let report = status.report(&block);
        let transcript = report
            .and_then(|r| r.transcript.clone())
            .or_else(|| rexomp_tab.omp_session_file.clone());
        let todo = report
            .and_then(|r| r.todo.clone())
            .filter(|todo| !todo.is_null())
            .or_else(|| {
                transcript
                    .as_deref()
                    .and_then(|path| self.transcript_todo(path))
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

    fn transcript_todo(&self, path: &str) -> Option<Value> {
        self.todos
            .scan(Path::new(path), |seen, line| {
                if !line.contains("todo") {
                    return;
                }
                let Ok(entry) = serde_json::from_str::<Value>(line) else {
                    return;
                };
                let message = &entry["message"];
                if message["role"] == "toolResult"
                    && message["toolName"] == "todo"
                    && !message["details"].is_null()
                {
                    *seen = Some(message["details"].clone());
                }
            })
            .flatten()
    }

    /// Tokens and dollars of a transcript and its subagents' (`<session>/*.jsonl`), read
    /// incrementally.
    pub(super) fn usage_of(&self, main: &Path) -> Option<(u64, f64)> {
        let subagents = fs::read_dir(main.with_extension(""))
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|e| e == "jsonl"));
        let (tokens, cost) = std::iter::once(main.to_path_buf())
            .chain(subagents)
            .filter_map(|path| {
                self.usage.scan(&path, |seen, line| {
                    if !line.contains("usage") {
                        return;
                    }
                    let Ok(line) = serde_json::from_str::<Value>(line) else {
                        return;
                    };
                    let usage = if line["usage"].is_object() {
                        &line["usage"]
                    } else {
                        &line["message"]["usage"]
                    };
                    seen.0 += usage["totalTokens"].as_u64().unwrap_or(0);
                    seen.1 += usage["cost"]["total"].as_f64().unwrap_or(0.0);
                })
            })
            .fold((0u64, 0f64), |(tokens, cost), seen| {
                (tokens + seen.0, cost + seen.1)
            });
        (tokens > 0).then_some((tokens, cost))
    }

    pub(super) fn usage_text(tokens: u64, cost: f64) -> String {
        let tokens = match tokens {
            t if t >= 1_000_000 => format!("{:.1}M", t as f64 / 1_000_000.0),
            t if t >= 1_000 => format!("{:.1}k", t as f64 / 1_000.0),
            t => t.to_string(),
        };
        format!("{tokens} tokens · ${cost:.2}")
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

    /// Image paths in the agent's last report (`write agent://…`), as rexomp 0.x lists them.
    pub(super) fn screenshots(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let Some(path) = rexomp_tab.omp_session_file.as_deref() else {
            return Ok(SourceData::default());
        };
        fs::metadata(path).map_err(|e| e.to_string())?;
        let report = self
            .reports
            .scan(Path::new(path), |seen, line| {
                if !line.contains("agent://") {
                    return;
                }
                let Ok(entry) = serde_json::from_str::<Value>(line) else {
                    return;
                };
                let message = &entry["message"];
                if message["role"] != "assistant" {
                    return;
                }
                let written = message["content"].as_array().and_then(|content| {
                    content.iter().rev().find_map(|c| {
                        let to_agent = c["arguments"]["path"]
                            .as_str()
                            .is_some_and(|p| p.starts_with("agent://"));
                        (c["type"] == "toolCall" && c["name"] == "write" && to_agent)
                            .then(|| c["arguments"]["content"].as_str().map(str::to_owned))
                            .flatten()
                    })
                });
                if written.is_some() {
                    *seen = written;
                }
            })
            .flatten();
        let items = report
            .unwrap_or_default()
            .split_whitespace()
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '/'))
            .filter(|w| {
                [".png", ".jpg", ".jpeg"]
                    .iter()
                    .any(|e| w.to_lowercase().ends_with(e))
            })
            .map(|w| {
                let name = Path::new(w)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                json!({"path": w, "name": name})
            })
            .collect();
        Ok(Self::records(items))
    }
}
