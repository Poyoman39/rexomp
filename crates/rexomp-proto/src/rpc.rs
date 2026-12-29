//! Client-core JSON-RPC 2.0, one message per line over the core's Unix socket (§12.7).
//!
//! Every method is an optimisation: when the core is unreachable, clients keep appending intents
//! and reading the overlay, which do not depend on this protocol.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::PROTOCOL_MAJOR;

/// Additive changes only; unknown methods answer `-32601` and clients fall back.
pub const PROTOCOL_MINOR: u32 = 2;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
/// The core does not host this plugin (not enabled when it started): the client runs it.
pub const PLUGIN_NOT_HOSTED: i64 = -32001;
/// The plugin's own failure, relayed.
pub const PLUGIN_FAILED: i64 = -32002;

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
    /// One call to a plugin the core hosts (§16.6).
    pub const PLUGIN_CALL: &str = "plugin.call";
    /// `command/run` of a plugin the core hosts; answers with the exit code and the output.
    pub const PLUGIN_COMMAND: &str = "plugin.command";
    /// The core's plugins: running, crashes, broken.
    pub const PLUGIN_STATUS: &str = "plugin.status";
    /// The config changed (`plugin enable|disable`): the core rebuilds its plugins.
    pub const PLUGIN_RELOAD: &str = "plugin.reload";
}

pub mod notification {
    pub const STATE_CHANGED: &str = "state.changed";
    pub const INBOX_AVAILABLE: &str = "inbox.available";
    pub const MEMORY_CHANGED: &str = "memory.changed";
    /// A plugin's `data/invalidate`: dashboards showing `plugin:<plugin>/<source>` refetch.
    pub const PLUGIN_INVALIDATE: &str = "plugin.invalidate";
}

pub mod topic {
    pub const STATE: &str = "state";
    pub const INBOX: &str = "inbox";
    pub const MEMORY: &str = "memory";
    pub const PLUGINS: &str = "plugins";
}

fn present<'de, D: Deserializer<'de>>(value: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(value).map(Some)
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
    /// `Some(null)` when the answer is null: only a missing one is `None`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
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
        T::deserialize(self.params.as_ref().unwrap_or(&Value::Null)).ok()
    }

    pub fn result<T: for<'de> Deserialize<'de>>(&self) -> Option<T> {
        T::deserialize(self.result.as_ref()?).ok()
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
    pub masters: usize,
    pub subscribers: usize,
}

#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Subscribe {
    pub topics: Vec<String>,
    /// Set by a master's extension, so `inbox.available` reaches the preferred master first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master: Option<String>,
    /// Set by a rexompTab's extension (its slug), so `inbox.available` for its own inbox reaches it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
    /// The block of an agent that may start subs and is no rexompTab, for its own inbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// A sub's id, for its own inbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct StateChanged {
    pub topic: String,
    pub rev: u64,
}

/// The inbox of the rexompTab, agent (by block) or sub that is set; the masters' when none is.
#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct InboxAvailable {
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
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
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "omp_session_file"
    )]
    pub session_file: Option<String>,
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
    /// A sub's id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    /// The harness's own session id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct AgentStatus {
    #[serde(default)]
    pub reports: BTreeMap<String, AgentReport>,
    #[serde(default)]
    pub statuses: BTreeMap<String, Value>,
}

impl AgentStatus {
    pub fn report(&self, block: &str) -> Option<&AgentReport> {
        self.reports.get(block)
    }

    pub fn get_state(&self, block: &str) -> &'static str {
        let agent = self
            .report(block)
            .and_then(|report| report.state.as_deref())
            .unwrap_or_default();
        let rex = self
            .statuses
            .get(block)
            .and_then(|status| status["record"]["state"].as_str())
            .unwrap_or_default();
        if agent == "waiting" || rex == "blocked" || rex == "question" {
            "waiting"
        } else if agent == "working" || rex == "working" {
            "working"
        } else {
            "idle"
        }
    }
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct PluginCall {
    pub plugin: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
    pub deadline_ms: u64,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PluginCommand {
    pub plugin: String,
    pub name: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub tty: bool,
    pub deadline_ms: u64,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PluginCommandResult {
    pub code: i32,
    pub output: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PluginInvalidate {
    pub plugin: String,
    pub source: String,
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::{AgentReport, AgentStatus, Message, StateChanged, method};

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

    #[test]
    fn a_null_result_is_an_answer_and_an_error_is_not() {
        let read = |message: Message| -> Message {
            serde_json::from_str(message.line().trim_end()).unwrap()
        };
        let null = read(Message::reply(1, Value::Null));
        assert_eq!(null.result::<Value>(), Some(Value::Null));
        assert_eq!(null.result::<()>(), Some(()));
        assert_eq!(null.result::<u64>(), None);
        assert_eq!(read(Message::failure(1, -1, "no")).result::<Value>(), None);
        assert_eq!(read(Message::request(1, "m", ())).result::<Value>(), None);
    }

    #[test]
    fn agent_status_keeps_its_wire_shape() {
        let report = AgentReport {
            block: "block:b".to_owned(),
            state: Some("working".to_owned()),
            ..AgentReport::default()
        };
        let status = AgentStatus {
            reports: [("block:b".to_owned(), report)].into(),
            statuses: [(
                "block:c".to_owned(),
                serde_json::json!({"record": {"state": "question"}}),
            )]
            .into(),
        };
        assert_eq!(
            serde_json::to_string(&status).unwrap(),
            r#"{"reports":{"block:b":{"block":"block:b","state":"working"}},"statuses":{"block:c":{"record":{"state":"question"}}}}"#
        );
        assert_eq!(
            (
                status.get_state("block:b"),
                status.get_state("block:c"),
                status.get_state("x")
            ),
            ("working", "waiting", "idle")
        );
    }
}
