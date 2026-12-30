use serde_json::Value;

use crate::TranscriptEntry;
use crate::claude::Claude;

/// What one line of a Codex rollout says. Replies come from their `item_completed` line: the
/// `response_item` copy also exists for the history a subagent inherits from its parent.
pub fn entries(line: &Value) -> Vec<TranscriptEntry> {
    let payload = &line["payload"];
    match line["type"].as_str() {
        Some("turn_context") => payload["effort"]
            .as_str()
            .map(|effort| TranscriptEntry::Effort(effort.to_owned()))
            .into_iter()
            .collect(),
        Some("token_usage_record") => {
            let model = payload["model"]
                .as_str()
                .map(|model| TranscriptEntry::Model(model.to_owned()));
            let usage =
                payload["usage"]["total_tokens"]
                    .as_u64()
                    .map(|tokens| TranscriptEntry::Usage {
                        tokens,
                        cost: 0.0,
                        message: payload["response_id"].as_str().map(str::to_owned),
                    });
            [model, usage].into_iter().flatten().collect()
        }
        Some("event_msg")
            if payload["type"] == "item_completed" && payload["item"]["type"] == "AgentMessage" =>
        {
            payload["item"]["content"]
                .as_array()
                .into_iter()
                .flatten()
                .rev()
                .filter_map(|part| part["text"].as_str())
                .find(|text| Claude::image_paths(text).next().is_some())
                .map(|text| TranscriptEntry::Report(text.to_owned()))
                .into_iter()
                .collect()
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::entries;
    use crate::TranscriptEntry;

    fn usage(tokens: u64) -> Value {
        json!({
            "input_tokens": tokens - 10,
            "cached_input_tokens": 60,
            "cache_write_input_tokens": 0,
            "output_tokens": 10,
            "reasoning_output_tokens": 4,
            "total_tokens": tokens
        })
    }

    #[test]
    fn a_usage_record_gives_the_model_and_the_tokens_of_its_own_response() {
        let line = json!({
            "timestamp": "2026-12-28T10:00:00.000Z",
            "ordinal": 9,
            "type": "token_usage_record",
            "payload": {
                "model": "gpt-test",
                "response_id": "resp_1",
                "usage": usage(100),
                "turn_token_usage": usage(500),
                "thread_token_usage": usage(9000)
            }
        });
        assert_eq!(
            entries(&line),
            [
                TranscriptEntry::Model("gpt-test".to_owned()),
                TranscriptEntry::Usage {
                    tokens: 100,
                    cost: 0.0,
                    message: Some("resp_1".to_owned())
                }
            ]
        );
    }

    #[test]
    fn a_running_total_is_not_counted_again() {
        [
            json!({"type": "event_msg", "payload": {"type": "token_count", "info": {
                "last_token_usage": usage(100), "total_token_usage": usage(9000)
            }}}),
            json!({"type": "compacted", "payload": {"latest_token_usage_record": {
                "model": "gpt-test", "response_id": "resp_1", "usage": usage(100)
            }}}),
        ]
        .iter()
        .for_each(|line| assert!(entries(line).is_empty(), "{line}"));
    }

    #[test]
    fn only_a_reply_naming_an_image_is_a_report() {
        let item = |kind: &str, text: &str| {
            json!({"type": "event_msg", "payload": {"type": "item_completed", "item": {
                "type": kind, "id": "msg_1", "content": [{"type": "Text", "text": text}]
            }}})
        };
        let text = "Done: ![home](/tmp/shots/home.png)";
        assert_eq!(
            entries(&item("AgentMessage", text)),
            [TranscriptEntry::Report(text.to_owned())]
        );
        assert!(entries(&item("AgentMessage", "Done.")).is_empty());
        assert!(entries(&item("UserMessage", text)).is_empty());
        let inherited = json!({"type": "response_item", "payload": {
            "type": "message", "role": "assistant",
            "content": [{"type": "output_text", "text": text}]
        }});
        assert!(entries(&inherited).is_empty());
    }
}
