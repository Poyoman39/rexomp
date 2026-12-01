//! Client-core JSON-RPC 2.0, one message per line over the core's Unix socket (§12.7).
//!
//! Every method is an optimisation: when the core is unreachable, clients keep appending intents
//! and reading the overlay, which do not depend on this protocol.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::PROTOCOL_MAJOR;

/// Additive changes only; unknown methods answer `-32601` and clients fall back.
pub const PROTOCOL_MINOR: u32 = 0;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;

pub mod method {
    pub const HELLO: &str = "hello";
    /// Notification: apply pending intents now.
    pub const INTENTS_KICK: &str = "intents.kick";
    pub const CORE_STATUS: &str = "core.status";
    /// Keeps the connection open for notifications of the given topics.
    pub const SUBSCRIBE: &str = "subscribe";
    /// Notification from a master's extension: it is alive in this block.
    pub const MASTER_REGISTER: &str = "master.register";
    /// Notification from an agent's extension: its state, activity, todo or transcript.
    pub const AGENT_REPORT: &str = "agent.report";
    /// The last reports and Rex program states, by block.
    pub const AGENT_STATUS: &str = "agent.status";
}

pub mod notification {
    pub const STATE_CHANGED: &str = "state.changed";
    pub const INBOX_AVAILABLE: &str = "inbox.available";
    pub const MEMORY_CHANGED: &str = "memory.changed";
}

pub mod topic {
    pub const STATE: &str = "state";
    pub const INBOX: &str = "inbox";
    pub const MEMORY: &str = "memory";
    pub const AGENTS: &str = "agents";
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Message {
    pub jsonrpc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl Message {
    fn new() -> Message {
        Message {
            jsonrpc: "2.0".to_owned(),
            id: None,
            method: None,
            params: None,
            result: None,
            error: None,
        }
    }

    pub fn request(id: u64, method: &str, params: impl Serialize) -> Message {
        Message {
            id: Some(id),
            ..Message::notification(method, params)
        }
    }

    pub fn notification(method: &str, params: impl Serialize) -> Message {
        Message {
            method: Some(method.to_owned()),
            params: serde_json::to_value(params).ok().filter(|v| !v.is_null()),
            ..Message::new()
        }
    }

    pub fn reply(id: u64, result: impl Serialize) -> Message {
        Message {
            id: Some(id),
            result: Some(serde_json::to_value(result).unwrap_or(Value::Null)),
            ..Message::new()
        }
    }

    pub fn failure(id: u64, code: i64, message: impl Into<String>) -> Message {
        Message {
            id: Some(id),
            error: Some(RpcError {
                code,
                message: message.into(),
            }),
            ..Message::new()
        }
    }

    /// One line on the wire, newline included.
    pub fn line(&self) -> String {
        let mut line = serde_json::to_string(self).unwrap_or_default();
        line.push('\n');
        line
    }

    pub fn params<T: for<'de> Deserialize<'de>>(&self) -> Option<T> {
        serde_json::from_value(self.params.clone().unwrap_or(Value::Null)).ok()
    }

    pub fn result<T: for<'de> Deserialize<'de>>(&self) -> Option<T> {
        serde_json::from_value(self.result.clone()?).ok()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
}

impl Version {
    pub const CURRENT: Version = Version {
        major: PROTOCOL_MAJOR,
        minor: PROTOCOL_MINOR,
    };
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct ClientHello {
    pub kind: String,
    pub version: String,
    pub pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: Version,
    pub client: ClientHello,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct HelloResult {
    pub protocol: Version,
    pub core_version: String,
    pub project: String,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct CoreStatus {
    pub version: String,
    pub pid: u32,
    pub pending: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldest_pending_age_ms: Option<u64>,
    pub rejected: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub masters: usize,
    pub subscribers: usize,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Subscribe {
    pub topics: Vec<String>,
    /// Set by a master's extension, so `inbox.available` reaches the preferred master first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct StateChanged {
    pub topic: String,
    pub rev: u64,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct InboxAvailable {
    pub count: usize,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct MemoryChanged {
    pub path: String,
    pub rev: String,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct MasterRegister {
    pub id: String,
    pub block: String,
    pub pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omp_session_file: Option<String>,
}

#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct AgentReport {
    pub block: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    /// `working`, `idle` or `waiting`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub todo: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::{Message, StateChanged, method};

    #[test]
    fn messages_round_trip_as_single_lines() {
        let request = Message::request(3, method::CORE_STATUS, ());
        assert_eq!(
            request.line(),
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"core.status\"}\n"
        );
        let note = Message::notification(
            "state.changed",
            StateChanged {
                topic: "state".to_owned(),
                rev: 9,
            },
        );
        let parsed: Message = serde_json::from_str(note.line().trim_end()).unwrap();
        assert_eq!(parsed.params::<StateChanged>().unwrap().rev, 9);
        let failure = Message::failure(4, super::METHOD_NOT_FOUND, "no such method");
        assert!(failure.line().contains("-32601"));
    }
}
