use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(60);

pub fn run_shell(command: &str, input: Option<&str>) -> Result<String, String> {
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(command)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run sh: {error}"))?;
    let pid = child.id();
    let stdin = child.stdin.take();
    let input = input.map(str::to_owned);
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        if let (Some(mut stdin), Some(input)) = (stdin, input) {
            stdin.write_all(input.as_bytes()).ok();
        }
        sender.send(child.wait_with_output()).ok()
    });
    match receiver.recv_timeout(TIMEOUT) {
        Ok(Ok(output)) if output.status.success() => {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        Ok(Ok(output)) => Err(
            first_line(&String::from_utf8_lossy(&output.stderr)).map_or_else(
                || format!("command failed ({})", output.status),
                str::to_string,
            ),
        ),
        Ok(Err(error)) => Err(format!("command failed: {error}")),
        Err(_) => {
            Command::new("kill")
                .arg("-9")
                .arg(pid.to_string())
                .status()
                .ok();
            Err(format!("command timed out after {}s", TIMEOUT.as_secs()))
        }
    }
}

pub fn first_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|line| !line.is_empty())
}
