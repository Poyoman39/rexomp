//! A short-lived `codex app-server`: JSON-RPC, one message per line on its stdin and stdout. It
//! creates the session before the TUI opens it, and is the only way to read Codex's queue.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rexomp_domain::update::parse_version;
use rexomp_proto::rpc::RpcError;
use serde::Deserialize;
use serde_json::{Value, json};

use super::flags::{HOOK_COUNT, Trusted};

const MINIMUM: (u64, u64, u64) = (0, 180, 0);
/// The first run in a new Codex home takes about 2 s.
const REPLY: Duration = Duration::from_secs(30);
const EXIT: Duration = Duration::from_secs(2);

#[derive(Deserialize)]
struct Incoming {
    id: Option<u64>,
    method: Option<String>,
    result: Option<Value>,
    error: Option<RpcError>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Thread {
    pub(super) id: String,
    pub(super) rollout: PathBuf,
    /// Whether the rollout has the format rexomp's transcript readers know.
    pub(super) paginated: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Queued {
    pub(super) id: String,
    pub(super) text: String,
}

struct Program {
    child: Child,
    errors: Option<JoinHandle<String>>,
}

pub(super) struct Server {
    input: Option<Box<dyn Write>>,
    lines: Receiver<String>,
    program: Option<Program>,
    next_id: u64,
    deadline: Duration,
}

impl Server {
    pub(super) fn launch(codex: &Path, flags: &[String], cwd: &Path) -> Result<Server, String> {
        let failed = |error: io::Error| format!("cannot run {}: {error}", codex.display());
        let mut child = Command::new(codex)
            .arg("app-server")
            .args(flags)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        let (Some(input), Some(output), Some(mut errors)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(failed(io::Error::other("no pipes")));
        };
        let errors = thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = errors.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        });
        let mut server = Server::over(output, input, REPLY);
        server.program = Some(Program {
            child,
            errors: Some(errors),
        });
        server.initialize()?;
        Ok(server)
    }

    fn over(
        output: impl Read + Send + 'static,
        input: impl Write + 'static,
        deadline: Duration,
    ) -> Server {
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            BufReader::new(output)
                .lines()
                .map_while(Result::ok)
                .try_for_each(|line| sender.send(line))
                .ok();
        });
        Server {
            input: Some(Box::new(input)),
            lines,
            program: None,
            next_id: 1,
            deadline,
        }
    }

    fn initialize(&mut self) -> Result<(), String> {
        let hello = self.call(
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
        self.write(&json!({"method": "initialized"}))
    }

    fn write(&mut self, message: &Value) -> Result<(), String> {
        let line = format!("{message}\n");
        let written = match &mut self.input {
            Some(input) => input
                .write_all(line.as_bytes())
                .and_then(|()| input.flush()),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        };
        written.map_err(|error| self.stopped(&error.to_string()))
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.write(&json!({"id": id, "method": method, "params": params}))?;
        let until = Instant::now() + self.deadline;
        loop {
            let line = match self
                .lines
                .recv_timeout(until.saturating_duration_since(Instant::now()))
            {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => {
                    return Err(format!(
                        "Codex did not answer {method} within {} s",
                        self.deadline.as_secs()
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => return Err(self.stopped(method)),
            };
            let Ok(message) = serde_json::from_str::<Incoming>(&line) else {
                continue;
            };
            // A `method` marks its own notifications and requests, whose ids are not ours.
            if message.method.is_some() || message.id != Some(id) {
                continue;
            }
            return match message.error {
                Some(error) => Err(format!("Codex refused {method}: {}", error.message)),
                None => Ok(message.result.unwrap_or_default()),
            };
        }
    }

    fn stopped(&mut self, during: &str) -> String {
        let errors = self
            .program
            .as_mut()
            .and_then(|program| {
                let _ = program.child.kill();
                program.errors.take()
            })
            .and_then(|errors| errors.join().ok())
            .unwrap_or_default();
        let last = errors.trim().lines().last().unwrap_or("no message");
        format!("codex app-server stopped ({during}): {last}")
    }

    /// The ids and hashes of rexomp's own hooks, which Codex runs only once trusted.
    pub(super) fn hooks(&mut self, cwd: &Path, command: &str) -> Result<Vec<Trusted>, String> {
        let listed = self.call("hooks/list", json!({"cwds": [cwd]}))?;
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
        let started = self.call("thread/start", json!({"cwd": cwd}))?;
        let thread = Self::thread("thread/start", &started)?;
        self.call(
            "thread/name/set",
            json!({"threadId": thread.id, "name": name}),
        )?;
        Ok(thread)
    }

    pub(super) fn read_thread(&mut self, id: &str) -> Result<Thread, String> {
        let read = self.call("thread/read", json!({"threadId": id}))?;
        Self::thread("thread/read", &read)
    }

    fn thread(method: &str, answer: &Value) -> Result<Thread, String> {
        let thread = &answer["thread"];
        match (thread["id"].as_str(), thread["path"].as_str()) {
            (Some(id), Some(path)) => Ok(Thread {
                id: id.to_owned(),
                rollout: path.into(),
                paginated: thread["historyMode"] == "paginated",
            }),
            _ => Err(format!("Codex answered {method} without a session file")),
        }
    }

    pub(super) fn queued(&mut self, thread: &str) -> Result<Vec<Queued>, String> {
        let mut queued = Vec::new();
        let mut cursor = Value::Null;
        loop {
            let page = self.call(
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
        self.call(
            "thread/queue/delete",
            json!({"threadId": thread, "queuedSubmissionId": item}),
        )
        .map(drop)
    }
}

/// Closing its stdin ends the server.
impl Drop for Server {
    fn drop(&mut self) {
        self.input = None;
        let Some(program) = &mut self.program else {
            return;
        };
        let until = Instant::now() + EXIT;
        while matches!(program.child.try_wait(), Ok(None)) {
            if Instant::now() >= until {
                let _ = program.child.kill();
                let _ = program.child.wait();
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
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

    use super::{Queued, Server};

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
        Server::over(ours.try_clone().unwrap(), ours, deadline)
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
        let mut silent = Server::over(ours.try_clone().unwrap(), ours, Duration::ZERO);
        let error = silent.read_thread("t").unwrap_err();
        assert!(error.contains("did not answer thread/read"), "{error}");
        let error = server(LONG, |_, _| None).read_thread("t").unwrap_err();
        assert!(error.contains("stopped"), "{error}");
    }
}
