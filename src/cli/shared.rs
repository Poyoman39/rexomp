use std::fmt::Display;
use std::process::ExitCode;
use std::time::Duration;

use rexomp_client::core::{CoreProcess, Started};
use rexomp_config::{Loader, Sources, Timeouts};
use rexomp_domain::ops::{ClientInfo, ClientKind};
use rexomp_store::clock::SystemClock;
use rexomp_store::paths::{Project, StateDir};

pub struct Shared;

impl Shared {
    pub fn state_dir() -> Result<StateDir, String> {
        let cwd = std::env::current_dir().map_err(|error| format!("current dir: {error}"))?;
        StateDir::from_env(&cwd).map_err(|error| error.to_string())
    }

    pub fn fail(error: impl Display) -> ExitCode {
        eprintln!("rexomp: {error}");
        ExitCode::FAILURE
    }

    /// §12.1 deadlines from the config of the project here, or the defaults.
    pub fn timeouts() -> Timeouts {
        let project = std::env::current_dir()
            .ok()
            .and_then(|cwd| Project::discover(&cwd))
            .map(|project| rexomp_config::Project {
                root: project.root,
                name: project.name,
            });
        let deadline = Duration::from_millis(500);
        match Sources::from_process(project) {
            Some(sources) => Loader::default().load(&sources, deadline).config.timeouts(),
            // No home directory, so no config files: the §12.1 values.
            None => Timeouts {
                rex: Duration::from_secs(3),
                git: Duration::from_secs(5),
                git_worktree: Duration::from_secs(60),
                fetch_interactive: Duration::from_secs(3),
                fetch_background: Duration::from_secs(30),
                gh: Duration::from_secs(5),
                omp_config: Duration::from_secs(5),
                omp_usage: Duration::from_secs(20),
            },
        }
    }

    pub fn client() -> ClientInfo {
        let var = |key| {
            std::env::var(key)
                .ok()
                .filter(|value: &String| !value.is_empty())
        };
        ClientInfo {
            kind: ClientKind::Cli,
            pid: std::process::id(),
            role: rexomp_domain::naming::role_from_env(var("REXOMP_ROLE")),
            block: var("REX_BLOCK"),
        }
    }

    pub fn age(ms: u64) -> String {
        let secs = ms / 1000;
        match secs {
            0..60 => format!("{secs}s"),
            60..3600 => format!("{}m", secs / 60),
            3600..86_400 => format!("{}h", secs / 3600),
            _ => format!("{}d", secs / 86_400),
        }
    }

    /// After queueing: starts the core if it is down (never waited on), and says how it stands.
    /// The intent is already durable, so a failed start is only reported.
    pub fn nudge_core(dir: &StateDir, autostart: bool) -> String {
        if !autostart {
            return match CoreProcess::running(dir) {
                Some(pid) => format!("core running, pid {pid}"),
                None => "core not running, not started".to_owned(),
            };
        }
        if rexomp_client::rpc::Core::kick(dir) {
            return "core running, kicked".to_owned();
        }
        let started = CoreProcess::binary()
            .map_err(|error| error.to_string())
            .and_then(|exe| {
                CoreProcess::autostart(dir, &exe, &SystemClock).map_err(|error| error.to_string())
            });
        match started {
            Ok(Started::AlreadyRunning(pid)) => format!("core running, pid {pid}"),
            Ok(Started::Spawned(pid)) => format!("core starting, pid {pid}"),
            Ok(Started::Throttled) => "core not running, start throttled".to_owned(),
            Err(error) => format!("core not started: {error}"),
        }
    }

    pub fn quote_line(words: &[String]) -> String {
        words
            .iter()
            .map(|word| Self::quote(word))
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn quote(arg: &str) -> String {
        if arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:@".contains(c))
        {
            arg.to_owned()
        } else {
            format!("'{}'", arg.replace('\'', "'\\''"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_line_keeps_a_shell_c_script_one_word() {
        let words = ["sh", "-c", "npm i --no-save && npm run storybook"].map(str::to_owned);
        assert_eq!(
            Shared::quote_line(&words),
            "sh -c 'npm i --no-save && npm run storybook'"
        );
    }
}
