use serde_json::Value;

use crate::AgentKind;

/// Text the assistant wrote, from one transcript line.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Answer {
    pub text: String,
    /// Claude writes one line per content block: those of one message share this id.
    pub message: Option<String>,
}

impl AgentKind {
    /// What a transcript `line` holds of the assistant's visible text, without tools or thinking.
    pub fn answer(self, line: &Value) -> Option<Answer> {
        let message = &line["message"];
        let (text, message) = match self {
            AgentKind::Omp if line["type"] == "message" && message["role"] == "assistant" => {
                (Self::texts(&message["content"]), None)
            }
            AgentKind::Claude if line["type"] == "assistant" && line["isSidechain"] != true => {
                (Self::texts(&message["content"]), message["id"].as_str())
            }
            AgentKind::Codex
                if line["type"] == "event_msg"
                    && line["payload"]["type"] == "item_completed"
                    && line["payload"]["item"]["type"] == "AgentMessage" =>
            {
                (Self::texts(&line["payload"]["item"]["content"]), None)
            }
            AgentKind::Agy if line["type"] == "PLANNER_RESPONSE" => (
                line["content"].as_str().unwrap_or_default().to_owned(),
                None,
            ),
            _ => return None,
        };
        let text = text.trim();
        (!text.is_empty()).then(|| Answer {
            text: text.to_owned(),
            message: message.map(str::to_owned),
        })
    }

    fn texts(content: &Value) -> String {
        content
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}
