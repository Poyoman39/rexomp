//! `rex events -s S --json` (§4.2, §14.3): the stream that keeps the core's view of panes and
//! program states current. The core reconnects it and sweeps as a backstop (P5).

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Sender;
use std::thread;

use serde_json::Value;

#[derive(Clone, PartialEq, Debug)]
pub enum RexEvent {
    BlockClosed {
        session: String,
        block: String,
    },
    /// What a program in a block says it does (idle, working, blocked… via OSC 7501), as one of
    /// the block's records: [`RexEvents::OWN`] is the agent's own, the others are its background jobs.
    ProgramStatus {
        session: String,
        block: String,
        id: String,
        status: Value,
    },
    ProgramStatusRemoved {
        session: String,
        block: String,
        ids: Vec<String>,
    },
    WindowClosed {
        session: String,
        window: String,
    },
}

pub struct RexEvents;

impl RexEvents {
    /// Id of the record reported without one.
    pub const OWN: &str = "";

    pub fn record_id(record: &Value) -> String {
        record["id"].as_str().unwrap_or(Self::OWN).to_owned()
    }

    /// Starts the stream of `session`, sending each event to `to` from a reader thread. The
    /// stream ends when the child exits; the caller restarts it.
    pub fn follow(session: &str, to: Sender<RexEvent>) -> std::io::Result<Child> {
        let mut child = Command::new("rex")
            .args(["--autostart=false", "events", "-s", session, "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        if let Some(stderr) = child.stderr.take() {
            let session = session.to_owned();
            thread::spawn(move || {
                let last = BufReader::new(stderr).lines().map_while(Result::ok).last();
                if let Some(last) = last {
                    tracing::warn!("rex events -s {session}: {last}");
                }
            });
        }
        let stdout = child.stdout.take();
        thread::spawn(move || {
            let Some(stdout) = stdout else {
                return;
            };
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else {
                    break;
                };
                if let Some(event) = Self::parse(&line)
                    && to.send(event).is_err()
                {
                    break;
                }
            }
        });
        Ok(child)
    }

    pub fn parse(line: &str) -> Option<RexEvent> {
        let value: Value = serde_json::from_str(line).ok()?;
        let payload = value.get("payload")?;
        let session = payload.get("session_id")?.as_str()?.to_owned();
        let event = payload.get("event")?;
        let inner = event.get("payload")?;
        let text = |key: &str| inner.get(key).and_then(Value::as_str).map(str::to_owned);
        match event.get("type")?.as_str()? {
            "block_closed" => Some(RexEvent::BlockClosed {
                session,
                block: text("block_id")?,
            }),
            "window_closed" => Some(RexEvent::WindowClosed {
                session,
                window: text("window_id")?,
            }),
            "block_event" => {
                let block = text("block_id")?;
                let payload = inner.get("payload")?;
                match text("name")?.as_str() {
                    "program_status_changed" => Some(RexEvent::ProgramStatus {
                        session,
                        block,
                        id: Self::record_id(&payload["record"]),
                        status: payload.clone(),
                    }),
                    "program_status_removed" => Some(RexEvent::ProgramStatusRemoved {
                        session,
                        block,
                        ids: payload["ids"]
                            .as_array()?
                            .iter()
                            .map(|id| id.as_str().unwrap_or(Self::OWN).to_owned())
                            .collect(),
                    }),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{RexEvent, RexEvents};

    fn line(event: serde_json::Value) -> String {
        json!({"type": "session_event", "payload": {"session_id": "session:s", "event": event}})
            .to_string()
    }

    #[test]
    fn parses_closures_and_program_states_and_skips_the_rest() {
        let closed = line(json!({"type": "block_closed", "payload": {"block_id": "block:b"}}));
        assert_eq!(
            RexEvents::parse(&closed),
            Some(RexEvent::BlockClosed {
                session: "session:s".to_owned(),
                block: "block:b".to_owned()
            })
        );
        let status = |payload| {
            RexEvents::parse(&line(
                json!({"type": "block_event", "payload": {"block_id": "block:b",
                "name": "program_status_changed", "payload": payload}}),
            ))
        };
        let own = json!({"record": {"state": "blocked", "app": "omp"}, "reason": "report"});
        let Some(RexEvent::ProgramStatus {
            id, status: own, ..
        }) = status(own)
        else {
            panic!("program status");
        };
        assert_eq!(
            (id.as_str(), &own["record"]["state"]),
            (RexEvents::OWN, &json!("blocked"))
        );
        let job = json!({"id": "jobs/a", "record": {"id": "jobs/a", "state": "working"}});
        assert!(matches!(status(job), Some(RexEvent::ProgramStatus { id, .. }) if id == "jobs/a"));
        let removed = line(
            json!({"type": "block_event", "payload": {"block_id": "block:b",
            "name": "program_status_removed", "payload": {"ids": ["jobs/a"], "reason": "clear"}}}),
        );
        assert!(matches!(
            RexEvents::parse(&removed),
            Some(RexEvent::ProgramStatusRemoved { ids, .. }) if ids == ["jobs/a"]
        ));
        let exited = line(
            json!({"type": "block_event", "payload": {"block_id": "block:b",
            "name": "child_exited", "payload": {"exit_code": 0}}}),
        );
        assert_eq!(RexEvents::parse(&exited), None);
        assert_eq!(RexEvents::parse("not json"), None);
    }
}
