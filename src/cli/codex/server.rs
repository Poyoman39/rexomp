//! A short-lived `codex app-server`: JSON-RPC, one message per line on its stdin and stdout. It
//! creates the session before the TUI opens it, and is the only way to read Codex's queue.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use rexomp_domain::update::parse_version;
use serde_json::{Value, json};

use super::flags::{HOOK_COUNT, Trusted};
use super::rpc::{Names, Rpc};

const MINIMUM: (u64, u64, u64) = (0, 180, 0);
/// The first run in a new Codex home takes about 2 s.
const REPLY: Duration = Duration::from_secs(30);
const NAMES: Names = Names {
    agent: "Codex",
    program: "codex app-server",
};

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Thread {
    pub(super) id: String,
    pub(super) rollout: PathBuf,
    pub(super) name: Option<String>,
    /// Whether the rollout has the format rexomp's transcript readers know.
    pub(super) paginated: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Queued {
    pub(super) id: String,
    pub(super) text: String,
}

pub(super) struct Server {
    rpc: Rpc,
}

impl Server {
    pub(super) fn launch(codex: &Path, flags: &[String], cwd: &Path) -> Result<Server, String> {
        let mut command = Command::new(codex);
        command.arg("app-server").args(flags).current_dir(cwd);
        let mut server = Server {
            rpc: Rpc::launch(&mut command, NAMES, REPLY)?,
        };
        server.initialize()?;
        Ok(server)
    }

    fn initialize(&mut self) -> Result<(), String> {
        let hello = self.rpc.call(
            "initialize",
            json!({
                "clientInfo": {"name": "rexomp", "title": "rexomp", "version": env!("CARGO_PKG_VERSION")},
                "capabilities": {"experimentalApi": true},
            }),
        )?;
        let agent = hello["userAgent"].as_str().unwrap_or_default();
        let version = agent
            .split_once('/')
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .unwrap_or("unknown");
        // The ChatGPT app ships pre-releases of the minimum, which work.
        if parse_version(version).is_none_or(|v| (v.major, v.minor, v.patch) < MINIMUM) {
            let (major, minor, patch) = MINIMUM;
            return Err(format!(
                "Codex {version} is too old: rexomp needs {major}.{minor}.{patch} or later (update it with `codex update`)"
            ));
        }
        self.rpc.write(&json!({"method": "initialized"}))
    }

    /// The ids and hashes of rexomp's own hooks, which Codex runs only once trusted.
    pub(super) fn hooks(&mut self, cwd: &Path, command: &str) -> Result<Vec<Trusted>, String> {
        let listed = self.rpc.call("hooks/list", json!({"cwds": [cwd]}))?;
        let entry = &listed["data"][0];
        let trusted: Vec<Trusted> = entry["hooks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|hook| hook["source"] == "sessionFlags" && hook["command"] == command)
            .filter_map(|hook| {
                Some(Trusted {
                    key: hook["key"].as_str()?.to_owned(),
                    hash: hook["currentHash"].as_str()?.to_owned(),
                })
            })
            .collect();
        if trusted.len() == HOOK_COUNT {
            return Ok(trusted);
        }
        Err(format!(
            "Codex took {} of rexomp's {HOOK_COUNT} hooks, and its write guards need them all: {} {}",
            trusted.len(),
            entry["warnings"],
            entry["errors"]
        ))
    }

    /// Creates a session. Naming it is what writes its rollout: unnamed, it cannot be resumed.
    pub(super) fn start_thread(&mut self, cwd: &Path, name: &str) -> Result<Thread, String> {
        let started = self.rpc.call("thread/start", json!({"cwd": cwd}))?;
        let thread = Self::thread("thread/start", &started)?;
        self.name_thread(&thread.id, name)?;
        Ok(thread)
    }

    pub(super) fn name_thread(&mut self, id: &str, name: &str) -> Result<(), String> {
        self.rpc
            .call("thread/name/set", json!({"threadId": id, "name": name}))
            .map(drop)
    }

    pub(super) fn read_thread(&mut self, id: &str) -> Result<Thread, String> {
        let read = self.rpc.call("thread/read", json!({"threadId": id}))?;
        Self::thread("thread/read", &read)
    }

    fn thread(method: &str, answer: &Value) -> Result<Thread, String> {
        let thread = &answer["thread"];
        match (thread["id"].as_str(), thread["path"].as_str()) {
            (Some(id), Some(path)) => Ok(Thread {
                id: id.to_owned(),
                rollout: path.into(),
                name: thread["name"].as_str().map(str::to_owned),
                paginated: thread["historyMode"] == "paginated",
            }),
            _ => Err(format!("Codex answered {method} without a session file")),
        }
    }

    pub(super) fn queued(&mut self, thread: &str) -> Result<Vec<Queued>, String> {
        let mut queued = Vec::new();
        let mut cursor = Value::Null;
        loop {
            let page = self.rpc.call(
                "thread/queue/list",
                json!({"threadId": thread, "cursor": cursor}),
            )?;
            queued.extend(
                page["data"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|item| {
                        Some(Queued {
                            id: item["id"].as_str()?.to_owned(),
                            text: item["input"]
                                .as_array()?
                                .iter()
                                .filter_map(|input| input["text"].as_str())
                                .collect(),
                        })
                    }),
            );
            cursor = page["nextCursor"].clone();
            if cursor.is_null() {
                return Ok(queued);
            }
        }
    }

    pub(super) fn unqueue(&mut self, thread: &str, item: &str) -> Result<(), String> {
        self.rpc
            .call(
                "thread/queue/delete",
                json!({"threadId": thread, "queuedSubmissionId": item}),
            )
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::thread;
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::{NAMES, Queued, Rpc, Server};

    fn over(stream: UnixStream, deadline: Duration) -> Server {
        Server {
            rpc: Rpc::over(stream.try_clone().unwrap(), stream, NAMES, deadline),
        }
    }

    /// A server answering each request with `answer(method, params)`, `None` hanging up.
    fn server(
        deadline: Duration,
        answer: impl Fn(&str, &Value) -> Option<Value> + Send + 'static,
    ) -> Server {
        let (ours, theirs) = UnixStream::pair().unwrap();
        thread::spawn(move || {
            let mut out = theirs.try_clone().unwrap();
            for line in BufReader::new(theirs).lines().map_while(Result::ok) {
                let request: Value = serde_json::from_str(&line).unwrap();
                let Some(id) = request["id"].as_u64() else {
                    continue;
                };
                let method = request["method"].as_str().unwrap();
                let Some(mut reply) = answer(method, &request["params"]) else {
                    return;
                };
                reply["id"] = json!(id);
                // Its own request may reuse our id, and noise is not an answer.
                let noise = json!({"id": id, "method": "item/tool/call", "params": {}});
                write!(out, "{noise}\nnot json\n{reply}\n").unwrap();
            }
        });
        over(ours, deadline)
    }

    const LONG: Duration = Duration::from_secs(5);

    fn version(agent: &'static str) -> Result<(), String> {
        server(LONG, move |_, _| {
            Some(json!({"result": {"userAgent": agent}}))
        })
        .initialize()
    }

    #[test]
    fn a_codex_older_than_the_minimum_is_named_in_the_error() {
        assert_eq!(version("rexomp/0.180.0 (Mac OS 27; arm64) rex"), Ok(()));
        assert_eq!(version("rexomp/0.180.0-alpha.5.1 (Mac OS)"), Ok(()));
        assert_eq!(version("rexomp/1.0.0 (Linux)"), Ok(()));
        let error = version("rexomp/0.179.9 (Mac OS)").unwrap_err();
        assert!(
            error.contains("0.179.9") && error.contains("0.180.0"),
            "{error}"
        );
        assert!(version("").is_err());
    }

    #[test]
    fn a_new_session_is_named_and_gives_its_rollout() {
        let mut server = server(LONG, |method, params| {
            Some(match method {
                "thread/start" => json!({"result": {"thread": {
                    "id": "t1", "path": "/r/rollout-t1.jsonl", "historyMode": "paginated"
                }}}),
                "thread/name/set" if params == &json!({"threadId": "t1", "name": "x"}) => {
                    json!({"result": {}})
                }
                _ => json!({"error": {"code": -1, "message": "unexpected"}}),
            })
        });
        let thread = server.start_thread(Path::new("/w"), "x").unwrap();
        assert_eq!(thread.rollout, Path::new("/r/rollout-t1.jsonl"));
        assert!(thread.paginated);
        let error = server.read_thread("t1").unwrap_err();
        assert_eq!(error, "Codex refused thread/read: unexpected");
    }

    #[test]
    fn a_missing_hook_is_an_error_not_a_session_without_guards() {
        let mut server = server(LONG, |_, _| {
            Some(json!({"result": {"data": [{
                "hooks": [
                    {"source": "sessionFlags", "command": "'r' _codex-hook", "key": "k", "currentHash": "h"},
                    {"source": "user", "command": "mine", "key": "u", "currentHash": "h"}
                ],
                "warnings": ["hooks are off"], "errors": []
            }]}}))
        });
        let error = server
            .hooks(Path::new("/w"), "'r' _codex-hook")
            .unwrap_err();
        assert!(
            error.contains("1 of rexomp's 8") && error.contains("hooks are off"),
            "{error}"
        );
    }

    #[test]
    fn the_queue_is_read_to_its_last_page() {
        let mut server = server(LONG, |_, params| {
            let item =
                |id: &str, text: &str| json!({"id": id, "input": [{"type": "text", "text": text}]});
            Some(json!({"result": match params["cursor"].as_str() {
                None => json!({"data": [item("1", "a")], "nextCursor": "next"}),
                Some(_) => json!({"data": [item("2", "b")], "nextCursor": null}),
            }}))
        });
        let queued = |id: &str, text: &str| Queued {
            id: id.to_owned(),
            text: text.to_owned(),
        };
        assert_eq!(
            server.queued("t"),
            Ok(vec![queued("1", "a"), queued("2", "b")])
        );
    }

    #[test]
    fn a_silent_or_dead_server_is_an_error() {
        let (ours, _theirs) = UnixStream::pair().unwrap();
        let mut silent = over(ours, Duration::ZERO);
        let error = silent.read_thread("t").unwrap_err();
        assert!(error.contains("did not answer thread/read"), "{error}");
        let error = server(LONG, |_, _| None).read_thread("t").unwrap_err();
        assert!(error.contains("stopped"), "{error}");
    }
}
