use crate::config::{self, Run};
use crate::{Result, git, tasks, zed};
use std::iter;
use std::net::TcpStream;
use std::thread;
use std::time::{Duration, Instant};

const PORT: &str = "rexomp-port";
const FIRST_PORT: u16 = 8000;
const PORT_STEP: usize = 10;
const START_TIMEOUT: Duration = Duration::from_secs(120);
const PROBE_INTERVAL: Duration = Duration::from_millis(500);

fn read_settings() -> Result<&'static Run> {
    config::tuning()
        .run
        .as_ref()
        .ok_or_else(|| "No [run] settings for this project".into())
}

fn resolve_port(branch: &str) -> Result<u16> {
    if let Some(stored) = git::branch_config(branch, PORT) {
        return Ok(stored.parse()?);
    }
    let taken: Vec<u16> = crate::run(
        "git",
        &["config", "--get-regexp", &format!("^branch\\..*\\.{PORT}$")],
    )
    .unwrap_or_default()
    .lines()
    .filter_map(|line| line.split_once(' ')?.1.trim().parse().ok())
    .collect();
    let port = (FIRST_PORT..=u16::MAX)
        .step_by(PORT_STEP)
        .find(|port| !taken.contains(port))
        .ok_or("No free port left for this worktree")?;
    git::set_branch_config(branch, PORT, &port.to_string())?;
    Ok(port)
}

fn format_url(settings: &Run, port: u16) -> String {
    settings.url.replace("{port}", &port.to_string())
}

pub fn start() -> Result<()> {
    let settings = read_settings()?;
    let port = resolve_port(&git::status()?.branch)?;
    let worktree = git::toplevel()?.to_string_lossy().into_owned();
    let task = zed::Task::new(
        "Project",
        settings.command.replace("{port}", &port.to_string()),
    );
    println!("{}", tasks::run(&task, &git::root()?, &worktree)?);
    let deadline = Instant::now() + START_TIMEOUT;
    let ready = iter::repeat_with(|| {
        let listening = TcpStream::connect(("localhost", port)).is_ok();
        if !listening {
            thread::sleep(PROBE_INTERVAL);
        }
        listening
    })
    .find(|listening| *listening || Instant::now() >= deadline)
    .unwrap_or(false);
    if !ready {
        return Err(format!(
            "Nothing answers on localhost:{port} after {} s: check the Project pane",
            START_TIMEOUT.as_secs()
        )
        .into());
    }
    println!("{}", format_url(settings, port));
    Ok(())
}

pub fn open() -> Result<()> {
    let settings = read_settings()?;
    let port = resolve_port(&git::status()?.branch)?;
    println!("{}", format_url(settings, port));
    Ok(())
}
