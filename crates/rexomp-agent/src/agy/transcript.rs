use serde_json::{Value, json};

use crate::TranscriptEntry;
use crate::claude::Claude;

/// What one line of agy's `transcript_full.jsonl` says. A line is written once, when its step
/// ends, but a rewind reuses step numbers: a response has no id of its own.
pub fn entries(line: &Value) -> Vec<TranscriptEntry> {
    if line["type"] != "PLANNER_RESPONSE" {
        return Vec::new();
    }
    let model = line["model"]
        .as_str()
        .map(|model| TranscriptEntry::Model(model.to_owned()));
    // `input_tokens` leaves the cached ones out.
    let usage = line["input_tokens"]
        .is_u64()
        .then(|| TranscriptEntry::Usage {
            tokens: ["input_tokens", "cache_read_tokens", "output_tokens"]
                .into_iter()
                .filter_map(|key| line[key].as_u64())
                .sum(),
            cost: 0.0,
            message: None,
        });
    let steps = line["tool_calls"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|call| call["name"] == "update_steps")
        .filter_map(|call| todo(&call["args"]))
        .map(TranscriptEntry::Todo);
    let report = line["content"]
        .as_str()
        .filter(|text| Claude::image_paths(text).next().is_some())
        .map(|text| TranscriptEntry::Report(text.replace("file://", "")));
    model
        .into_iter()
        .chain(usage)
        .chain(steps)
        .chain(report)
        .collect()
}

/// The arguments of an `update_steps` call as the todo list the dashboard shows.
pub fn todo(args: &Value) -> Option<Value> {
    let tasks: Vec<Value> = args["steps"]
        .as_array()?
        .iter()
        .map(|step| {
            let status = match step["status"].as_str() {
                Some("done") => "completed",
                Some("skipped" | "failed") => "abandoned",
                Some(status) => status,
                None => "pending",
            };
            json!({"content": step["title"], "status": status})
        })
        .collect();
    Some(json!({"phases": [{"name": "Tasks", "tasks": tasks}]}))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::entries;
    use crate::TranscriptEntry;

    fn response(fields: Value) -> Value {
        let mut line = json!({
            "step_index": 1,
            "source": "MODEL",
            "type": "PLANNER_RESPONSE",
            "status": "DONE",
            "created_at": "2026-12-28T10:00:00Z"
        });
        line.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        line
    }

    #[test]
    fn a_response_gives_its_model_and_its_tokens_with_the_cached_ones() {
        assert_eq!(
            entries(&response(json!({
                "model": "gemini-test-high",
                "input_tokens": 40,
                "cache_read_tokens": 60,
                "output_tokens": 12,
                "content": "Done."
            }))),
            [
                TranscriptEntry::Model("gemini-test-high".to_owned()),
                TranscriptEntry::Usage {
                    tokens: 112,
                    cost: 0.0,
                    message: None
                }
            ]
        );
    }

    #[test]
    fn the_steps_of_a_response_become_the_todo_list() {
        let line = response(json!({"tool_calls": [
            {"name": "read_file", "args": {"Path": "/a"}},
            {"name": "update_steps", "args": {"steps": [
                {"title": "Read", "status": "done"},
                {"title": "Fix", "status": "in_progress"},
                {"title": "Test", "status": "pending"},
                {"title": "Lint", "status": "skipped"},
                {"title": "Push", "status": "failed"}
            ]}},
            {"name": "wait"}
        ]}));
        assert_eq!(
            entries(&line),
            [TranscriptEntry::Todo(
                json!({"phases": [{"name": "Tasks", "tasks": [
                    {"content": "Read", "status": "completed"},
                    {"content": "Fix", "status": "in_progress"},
                    {"content": "Test", "status": "pending"},
                    {"content": "Lint", "status": "abandoned"},
                    {"content": "Push", "status": "abandoned"}
                ]}]})
            )]
        );
    }

    #[test]
    fn only_a_reply_naming_an_image_is_a_report() {
        assert_eq!(
            entries(&response(
                json!({"content": "Done: ![home](file:///tmp/shots/home.png)"})
            )),
            [TranscriptEntry::Report(
                "Done: ![home](/tmp/shots/home.png)".to_owned()
            )]
        );
        assert!(entries(&response(json!({"content": "Done."}))).is_empty());
        assert!(
            entries(&response(json!({
                "thinking": "/tmp/a.png",
                "tool_calls": [{"name": "read_file", "args": {"Path": "/tmp/a.png"}}]
            })))
            .is_empty()
        );
        ["USER_INPUT", "GENERIC", "SYSTEM_MESSAGE", "CHECKPOINT"]
            .into_iter()
            .for_each(|kind| {
                let line = json!({"type": kind, "content": "see /tmp/mine.png"});
                assert!(entries(&line).is_empty(), "{kind}");
            });
    }
}
