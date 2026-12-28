//! Codex's sandbox refuses what some `rexomp` commands do themselves: git refs, worktrees beside
//! the checkout, signals to the init runner. The runner, outside the sandbox, runs those few for
//! its own agent: same binary, the runner's identity, never a shell.

use std::fs::{self, DirBuilder, File, Permissions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use rexomp_client::core::RELAY_ENV;
use rexomp_exec::Process;
use rexomp_store::paths::StateDir;
use serde::{Deserialize, Serialize};

use crate::cli::shared::Shared;

const COMMANDS: [&str; 5] = ["spawn", "wrap", "respawn", "reinit", "sync-main"];
const REQUEST: Duration = Duration::from_secs(5);
const FOLLOW: Duration = Duration::from_millis(50);

#[derive(Serialize, Deserialize)]
struct Request {
    argv: Vec<String>,
    cwd: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stdin: Option<String>,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "snake_case")]
enum Reply {
    Out(String),
    Err(String),
    Exit(u8),
}

fn relayed(argv: &[String]) -> bool {
    argv.first()
        .is_some_and(|command| COMMANDS.contains(&command.as_str()))
}

/// In Codex's sandbox, has the runner run this command and returns its exit code; `None` anywhere
/// else and for every command that works in place.
pub fn forward() -> Option<ExitCode> {
    let socket = std::env::var_os(RELAY_ENV)?;
    let argv: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    if !relayed(&argv) {
        return None;
    }
    let result = send(
        Path::new(&socket),
        argv,
        &mut io::stdout(),
        &mut io::stderr(),
    );
    Some(result.map_or_else(Shared::fail, ExitCode::from))
}

fn send(
    socket: &Path,
    argv: Vec<String>,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<u8, String> {
    let gone = |error: io::Error| {
        format!(
            "the Codex pane that runs this command outside the sandbox does not answer ({error}); run it in a terminal"
        )
    };
    let mut stream = UnixStream::connect(socket).map_err(gone)?;
    let stdin = argv
        .iter()
        .any(|arg| arg == "/dev/stdin")
        .then(|| io::read_to_string(io::stdin()))
        .transpose()
        .map_err(|error| format!("reading stdin: {error}"))?;
    let request = Request {
        argv,
        cwd: std::env::current_dir().unwrap_or_default(),
        stdin,
    };
    write_line(&mut stream, &request).map_err(gone)?;
    for line in BufReader::new(stream).lines() {
        let line = line.map_err(gone)?;
        match serde_json::from_str(&line).map_err(|error| format!("relay: {error}"))? {
            Reply::Out(text) => out.write_all(text.as_bytes()),
            Reply::Err(text) => err.write_all(text.as_bytes()),
            Reply::Exit(code) => return Ok(code),
        }
        .map_err(|error| error.to_string())?;
    }
    Err("the Codex pane closed before this command ended; it goes on without its output".to_owned())
}

fn write_line(stream: &mut UnixStream, value: &impl Serialize) -> io::Result<()> {
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    stream.write_all(&line)
}

/// The runner's side: listens until dropped.
pub(super) struct Relay {
    socket: PathBuf,
}

impl Relay {
    pub(super) fn start(dir: &StateDir, bin: PathBuf) -> io::Result<Relay> {
        let folder = dir
            .socket()
            .parent()
            .map_or_else(|| dir.path().join("relay"), |parent| parent.join("relay"));
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)?;
        Self::prune(&folder);
        let socket = folder.join(std::process::id().to_string());
        let listener = UnixListener::bind(&socket)?;
        let relay = Relay { socket };
        fs::set_permissions(&relay.socket, Permissions::from_mode(0o600))?;
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (bin, folder) = (bin.clone(), folder.clone());
                thread::spawn(move || serve(stream, &bin, &folder));
            }
        });
        Ok(relay)
    }

    pub(super) fn socket(&self) -> &Path {
        &self.socket
    }

    /// Sockets of runners that died, and one a former process with this pid left.
    fn prune(folder: &Path) {
        fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .and_then(|name| name.parse().ok())
                    .is_some_and(|pid| pid == std::process::id() || !Process::alive(pid))
            })
            .for_each(|entry| {
                let _ = fs::remove_file(entry.path());
            });
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket);
    }
}

fn serve(mut stream: UnixStream, bin: &Path, folder: &Path) {
    let code = match run(&mut stream, bin, folder) {
        Ok(code) => code,
        Err(error) => {
            let _ = write_line(&mut stream, &Reply::Err(format!("rexomp: {error}\n")));
            1
        }
    };
    let _ = write_line(&mut stream, &Reply::Exit(code));
}

fn run(stream: &mut UnixStream, bin: &Path, folder: &Path) -> io::Result<u8> {
    stream.set_read_timeout(Some(REQUEST))?;
    let mut line = String::new();
    BufReader::new(&*stream).read_line(&mut line)?;
    let request: Request = serde_json::from_str(&line)?;
    if !relayed(&request.argv) {
        return Err(io::Error::other(format!(
            "only {} run outside Codex's sandbox",
            COMMANDS.join(", ")
        )));
    }
    // Files, not pipes: `wrap` closes this very pane, and must not die of a closed output.
    let (out, mut out_tail) = scratch(folder)?;
    let (err, mut err_tail) = scratch(folder)?;
    let stdin = match request.stdin {
        Some(text) => {
            let (mut write, read) = scratch(folder)?;
            write.write_all(text.as_bytes())?;
            Stdio::from(read)
        }
        None => Stdio::null(),
    };
    // A worktree already removed: the commands find the project by its state dir.
    let cwd = if request.cwd.is_dir() {
        request.cwd.as_path()
    } else {
        Path::new("/")
    };
    let mut child = Command::new(bin)
        .args(&request.argv)
        .current_dir(cwd)
        .env_remove(RELAY_ENV)
        .stdin(stdin)
        .stdout(out)
        .stderr(err)
        .process_group(0)
        .spawn()?;
    let mut listening = true;
    loop {
        let ended = child.try_wait()?;
        let copied = copy(&mut out_tail, stream, Reply::Out, &mut listening)?
            | copy(&mut err_tail, stream, Reply::Err, &mut listening)?;
        match ended {
            Some(status) => {
                return Ok(u8::try_from(rexomp_exec::exit_code(status)).unwrap_or(1));
            }
            None if !copied => thread::sleep(FOLLOW),
            None => {}
        }
    }
}

/// A file only its two handles reach, one to write and one to read from the start.
fn scratch(folder: &Path) -> io::Result<(File, File)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = folder.join(format!(
        "{}.{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let write = File::create(&path)?;
    let read = File::open(&path);
    fs::remove_file(&path)?;
    Ok((write, read?))
}

/// Sends what the file gained since the last call. A client that left does not stop the command.
fn copy(
    tail: &mut File,
    stream: &mut UnixStream,
    reply: fn(String) -> Reply,
    listening: &mut bool,
) -> io::Result<bool> {
    let mut bytes = Vec::new();
    tail.read_to_end(&mut bytes)?;
    if bytes.is_empty() {
        return Ok(false);
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    *listening = *listening && write_line(stream, &reply(text)).is_ok();
    Ok(true)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::thread;
    use std::time::{Duration, Instant};

    use rexomp_store::paths::StateDir;

    use super::{Relay, Request, send, write_line};

    fn script(dir: &Path, text: &str) -> PathBuf {
        let path = dir.join("rexomp");
        fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn call(socket: &Path, argv: &[&str]) -> (Result<u8, String>, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let argv = argv.iter().map(|arg| (*arg).to_owned()).collect();
        let result = send(socket, argv, &mut out, &mut err);
        (
            result,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn an_allowed_command_runs_with_its_arguments_output_and_code() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = script(tmp.path(), "printf '%s|' \"$@\"; echo oops >&2; exit 3");
        let relay = Relay::start(&StateDir::new(tmp.path().join("s")), bin).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(relay.socket()), 0o600);
        assert_eq!(mode(relay.socket().parent().unwrap()), 0o700);
        assert_eq!(
            call(relay.socket(), &["spawn", "a b", "$(id); é"]),
            (Ok(3), "spawn|a b|$(id); é|".to_owned(), "oops\n".to_owned())
        );
    }

    #[test]
    fn any_other_command_is_refused_without_running() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = script(tmp.path(), "echo ran");
        let relay = Relay::start(&StateDir::new(tmp.path().join("s")), bin).unwrap();
        for argv in [&["term", "--", "sh"][..], &["config", "set"], &[]] {
            let (code, out, err) = call(relay.socket(), argv);
            assert_eq!((code, out.as_str()), (Ok(1), ""), "{argv:?}");
            assert!(err.contains("only spawn, wrap"), "{err}");
        }
    }

    #[test]
    fn a_command_ends_its_work_after_its_client_left() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = script(
            tmp.path(),
            "read go; echo started; until [ -e left ]; do sleep 0.01; done; echo out; echo err >&2; mv left \"$go\"",
        );
        let relay = Relay::start(&StateDir::new(tmp.path().join("s")), bin).unwrap();
        let mut stream = UnixStream::connect(relay.socket()).unwrap();
        let request = Request {
            argv: vec!["wrap".to_owned()],
            cwd: tmp.path().to_owned(),
            stdin: Some("ended\n".to_owned()),
        };
        write_line(&mut stream, &request).unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        assert_eq!(line, "{\"out\":\"started\\n\"}\n");
        drop(stream);
        fs::write(tmp.path().join("left"), "").unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while !tmp.path().join("ended").exists() {
            assert!(Instant::now() < until, "the command died with its client");
            thread::yield_now();
        }
    }

    #[test]
    fn a_relay_that_is_gone_is_an_error_and_its_socket_goes_with_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        let relay = Relay::start(&dir, PathBuf::from("/bin/echo")).unwrap();
        let socket = relay.socket().to_owned();
        drop(relay);
        assert!(!socket.exists());
        assert!(
            call(&socket, &["wrap"])
                .0
                .unwrap_err()
                .contains("does not answer")
        );

        fs::write(&socket, "left by a dead runner").unwrap();
        assert!(Relay::start(&dir, PathBuf::from("/bin/echo")).is_ok());
    }
}
