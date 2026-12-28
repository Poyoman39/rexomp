//! JSON-RPC with a short-lived child, one message per line on its stdin and stdout: Codex's
//! app-server and agy's `acp`.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rexomp_proto::rpc::RpcError;
use serde::Deserialize;
use serde_json::{Value, json};

const EXIT: Duration = Duration::from_secs(2);

#[derive(Deserialize)]
struct Incoming {
    id: Option<u64>,
    method: Option<String>,
    result: Option<Value>,
    error: Option<RpcError>,
}

struct Program {
    child: Child,
    errors: Option<JoinHandle<String>>,
}

/// How errors name the other side.
#[derive(Clone, Copy)]
pub(in crate::cli) struct Names {
    pub(in crate::cli) agent: &'static str,
    pub(in crate::cli) program: &'static str,
}

pub(in crate::cli) struct Rpc {
    names: Names,
    input: Option<Box<dyn Write>>,
    lines: Receiver<String>,
    program: Option<Program>,
    next_id: u64,
    deadline: Duration,
}

impl Rpc {
    pub(in crate::cli) fn launch(
        command: &mut Command,
        names: Names,
        deadline: Duration,
    ) -> Result<Rpc, String> {
        let program = command.get_program().to_owned();
        let failed =
            |error: io::Error| format!("cannot run {}: {error}", program.to_string_lossy());
        let mut child = command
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
        let mut rpc = Rpc::over(output, input, names, deadline);
        rpc.program = Some(Program {
            child,
            errors: Some(errors),
        });
        Ok(rpc)
    }

    pub(in crate::cli) fn over(
        output: impl Read + Send + 'static,
        input: impl Write + 'static,
        names: Names,
        deadline: Duration,
    ) -> Rpc {
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            BufReader::new(output)
                .lines()
                .map_while(Result::ok)
                .try_for_each(|line| sender.send(line))
                .ok();
        });
        Rpc {
            names,
            input: Some(Box::new(input)),
            lines,
            program: None,
            next_id: 1,
            deadline,
        }
    }

    pub(in crate::cli) fn write(&mut self, message: &Value) -> Result<(), String> {
        let line = format!("{message}\n");
        let written = match &mut self.input {
            Some(input) => input
                .write_all(line.as_bytes())
                .and_then(|()| input.flush()),
            None => Err(io::ErrorKind::BrokenPipe.into()),
        };
        written.map_err(|error| self.stopped(&error.to_string()))
    }

    pub(in crate::cli) fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.write(&json!({"id": id, "method": method, "params": params}))?;
        let agent = self.names.agent;
        let until = Instant::now() + self.deadline;
        loop {
            let line = match self
                .lines
                .recv_timeout(until.saturating_duration_since(Instant::now()))
            {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => {
                    return Err(format!(
                        "{agent} did not answer {method} within {} s",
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
                Some(error) => Err(format!("{agent} refused {method}: {}", error.message)),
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
        format!("{} stopped ({during}): {last}", self.names.program)
    }
}

/// Closing its stdin ends the child.
impl Drop for Rpc {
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
