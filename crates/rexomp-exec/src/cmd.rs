//! One subprocess with a deadline (§12.1): its own process group, killed whole on expiry, stdin
//! closed unless given, stdout (unless sent to a file) and stderr captured up to 4 MB each.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

const CAP: usize = 4 * 1024 * 1024;
/// After a kill, how long to wait for the pipes to close before giving up on the output.
const DRAIN: Duration = Duration::from_millis(500);

#[derive(Clone, Debug)]
pub struct Cmd {
    program: OsString,
    args: Vec<OsString>,
    cwd: Option<PathBuf>,
    env: Vec<(OsString, OsString)>,
    clear_env: bool,
    deadline: Duration,
    stdout_file: Option<PathBuf>,
    stdin: Option<String>,
    answers: Option<Answers>,
}

/// The lines a server prints before it is stopped.
#[derive(Clone, Copy, Debug)]
struct Answers {
    count: usize,
    is_answer: fn(&str) -> bool,
}

impl Cmd {
    pub fn new(program: impl AsRef<OsStr>, deadline: Duration) -> Cmd {
        Cmd {
            program: program.as_ref().to_owned(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            clear_env: false,
            deadline,
            stdout_file: None,
            stdin: None,
            answers: None,
        }
    }

    /// `git` with machine-readable output, no prompt, and reads that never take the index lock.
    pub fn git(deadline: Duration) -> Cmd {
        Cmd::new("git", deadline)
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
    }

    pub fn gh(deadline: Duration) -> Cmd {
        Cmd::new("gh", deadline)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("NO_COLOR", "1")
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Cmd {
        self.args.push(arg.as_ref().to_owned());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Cmd
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        self.args
            .extend(args.into_iter().map(|arg| arg.as_ref().to_owned()));
        self
    }

    pub fn cwd(mut self, dir: impl AsRef<Path>) -> Cmd {
        self.cwd = Some(dir.as_ref().to_owned());
        self
    }

    pub fn env(mut self, key: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Cmd {
        self.env
            .push((key.as_ref().to_owned(), value.as_ref().to_owned()));
        self
    }

    pub fn env_clear(mut self) -> Cmd {
        self.clear_env = true;
        self
    }

    pub fn stdout_to(mut self, file: impl AsRef<Path>) -> Cmd {
        self.stdout_file = Some(file.as_ref().to_owned());
        self
    }

    pub fn stdin(mut self, text: impl Into<String>) -> Cmd {
        self.stdin = Some(text.into());
        self
    }

    /// For a server, which does not exit by itself: its stdin stays open until it has printed
    /// `count` lines that satisfy `is_answer`, then it is stopped and counts as a success.
    pub fn until(mut self, count: usize, is_answer: fn(&str) -> bool) -> Cmd {
        self.answers = Some(Answers { count, is_answer });
        self
    }

    pub fn deadline(&self) -> Duration {
        self.deadline
    }

    pub fn program(&self) -> &OsStr {
        &self.program
    }

    pub fn argv(&self) -> &[OsString] {
        &self.args
    }
}

/// The command line, for messages: `git -C /repo status`.
impl fmt::Display for Cmd {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.program.to_string_lossy())?;
        for arg in &self.args {
            write!(f, " {}", arg.to_string_lossy())?;
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Output {
    /// The exit code, or 128 + the signal that ended it.
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == 0
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    #[error("{cmd}: {source}")]
    Spawn { cmd: String, source: io::Error },
    #[error("{cmd} did not finish within {} ms", after.as_millis())]
    Timeout { cmd: String, after: Duration },
}

/// Runs commands; [`System`] for real, scripted fakes in adapter tests.
pub trait Runner: Send + Sync {
    fn run(&self, cmd: &Cmd) -> Result<Output, ExecError>;
}

pub struct System;

enum Event {
    Exited(io::Result<ExitStatus>),
    Answered,
}

impl Runner for System {
    fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
        let start = Instant::now();
        let stdout = match &cmd.stdout_file {
            Some(file) => {
                File::create(file)
                    .map(Stdio::from)
                    .map_err(|source| ExecError::Spawn {
                        cmd: cmd.to_string(),
                        source,
                    })?
            }
            None => Stdio::piped(),
        };
        let mut command = Command::new(&cmd.program);
        command
            .args(&cmd.args)
            .stdin(if cmd.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(stdout)
            .stderr(Stdio::piped())
            .process_group(0);
        if cmd.clear_env {
            command.env_clear();
        }
        if let Some(dir) = &cmd.cwd {
            command.current_dir(dir);
        }
        for (key, value) in &cmd.env {
            command.env(key, value);
        }
        let mut child = command.spawn().map_err(|source| ExecError::Spawn {
            cmd: cmd.to_string(),
            source,
        })?;
        let pgid = child.id();
        let (events, events_rx) = mpsc::channel();
        let stdin_open = Self::feed(&mut child, cmd);
        let pipes = Self::drain(&mut child, cmd.answers, events.clone());
        thread::spawn(move || {
            let _ = events.send(Event::Exited(child.wait()));
        });

        let status = match events_rx.recv_timeout(cmd.deadline) {
            Ok(Event::Exited(status)) => Some(status),
            Ok(Event::Answered) => {
                drop(stdin_open);
                if events_rx.recv_timeout(DRAIN).is_err() {
                    Self::kill_group(pgid);
                }
                None
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                Self::kill_group(pgid);
                return Err(ExecError::Timeout {
                    cmd: cmd.to_string(),
                    after: cmd.deadline,
                });
            }
        };
        let code = match status {
            Some(status) => crate::exit_code(status.map_err(|source| ExecError::Spawn {
                cmd: cmd.to_string(),
                source,
            })?),
            None => 0,
        };
        // A grandchild may still hold the pipes open: wait only for what is left of the deadline.
        let left = cmd.deadline.saturating_sub(start.elapsed()).max(DRAIN);
        let (stdout, stderr) = match pipes.recv_timeout(left) {
            Ok(both) => both,
            Err(_) => {
                Self::kill_group(pgid);
                (String::new(), String::new())
            }
        };
        Ok(Output {
            code,
            stdout,
            stderr,
        })
    }
}

impl System {
    /// Writes the stdin of `cmd`; a server's closes when the returned sender is dropped.
    fn feed(child: &mut Child, cmd: &Cmd) -> Option<mpsc::Sender<()>> {
        let text = cmd.stdin.clone()?;
        let mut stdin = child.stdin.take()?;
        let (open, closed) = mpsc::channel();
        thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
            let _ = closed.recv();
        });
        cmd.answers.map(|_| open)
    }

    fn drain(
        child: &mut Child,
        answers: Option<Answers>,
        events: mpsc::Sender<Event>,
    ) -> mpsc::Receiver<(String, String)> {
        let (tx, rx) = mpsc::channel();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        thread::spawn(move || {
            let err = thread::spawn(move || Self::read_capped(stderr, |_| {}));
            let mut seen = 0;
            let mut left = answers.map_or(0, |answers| answers.count);
            let out = Self::read_capped(stdout, |kept| {
                let Some(answers) = answers.filter(|_| left > 0) else {
                    return;
                };
                while let Some(end) = kept[seen..].iter().position(|byte| *byte == b'\n') {
                    let line = String::from_utf8_lossy(&kept[seen..seen + end]);
                    seen += end + 1;
                    if (answers.is_answer)(&line) {
                        left -= 1;
                        if left == 0 {
                            let _ = events.send(Event::Answered);
                            return;
                        }
                    }
                }
            });
            let err = err.join().unwrap_or_default();
            let _ = tx.send((out, err));
        });
        rx
    }

    /// `on_read` sees everything kept so far after each read.
    fn read_capped(pipe: Option<impl Read>, mut on_read: impl FnMut(&[u8])) -> String {
        let Some(mut pipe) = pipe else {
            return String::new();
        };
        let mut kept = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                // Past the cap, keep reading so the child never blocks on a full pipe.
                Ok(read) => {
                    let room = CAP.saturating_sub(kept.len());
                    kept.extend_from_slice(&chunk[..read.min(room)]);
                    on_read(&kept);
                }
            }
        }
        String::from_utf8_lossy(&kept).into_owned()
    }

    fn kill_group(pgid: u32) {
        let _ = crate::Process::signal_group(pgid, libc::SIGKILL);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Cmd, ExecError, Runner, System};

    const LONG: Duration = Duration::from_secs(10);

    #[test]
    fn captures_output_and_the_exit_code() {
        let cmd = Cmd::new("sh", LONG).args(["-c", "printf out; printf err >&2; exit 3"]);
        let output = System.run(&cmd).unwrap();
        assert_eq!(
            (output.code, output.stdout.as_str(), output.stderr.as_str()),
            (3, "out", "err")
        );
        assert_eq!(cmd.to_string(), "sh -c printf out; printf err >&2; exit 3");
    }

    #[test]
    fn a_signal_is_128_plus_its_number() {
        let output = System
            .run(&Cmd::new("sh", LONG).args(["-c", "kill -9 $$"]))
            .unwrap();
        assert_eq!(output.code, 137);
    }

    #[test]
    fn a_missed_deadline_is_a_timeout() {
        // A zero deadline expires at once, so this never waits for the sleep.
        let cmd = Cmd::new("sh", Duration::ZERO).args(["-c", "sleep 30"]);
        let error = System.run(&cmd).unwrap_err();
        assert!(matches!(error, ExecError::Timeout { .. }), "{error}");
    }

    #[test]
    fn a_server_is_stopped_once_it_has_answered() {
        let cmd = Cmd::new("sh", LONG)
            .args(["-c", "cat; echo closed; exit 1"])
            .stdin("noise\nanswer 1\nanswer 2\n")
            .until(2, |line| line.starts_with("answer"));
        let output = System.run(&cmd).unwrap();
        assert_eq!(
            (output.code, output.stdout.as_str()),
            (0, "noise\nanswer 1\nanswer 2\nclosed\n")
        );
    }

    #[test]
    fn a_server_that_never_answers_is_a_timeout_and_one_that_dies_keeps_its_code() {
        let server = |script: &str, deadline| {
            System.run(
                &Cmd::new("sh", deadline)
                    .args(["-c", script])
                    .stdin("question\n")
                    .until(1, |_| true),
            )
        };
        let error = server("sleep 30", Duration::ZERO).unwrap_err();
        assert!(matches!(error, ExecError::Timeout { .. }), "{error}");
        assert_eq!(server("exit 3", LONG).unwrap().code, 3);
    }

    #[test]
    fn a_missing_program_is_a_spawn_error() {
        let error = System
            .run(&Cmd::new("rexomp-no-such-program", LONG))
            .unwrap_err();
        assert!(matches!(error, ExecError::Spawn { .. }));
    }
}
