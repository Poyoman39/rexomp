use std::fmt::Display;
use std::process::ExitCode;

use rexomp_client::core::{CoreProcess, Started};
use rexomp_domain::ops::{ClientInfo, ClientKind};
use rexomp_store::clock::SystemClock;
use rexomp_store::paths::StateDir;

pub struct Shared;

impl Shared {
    pub fn state_dir() -> Result<StateDir, String> {
        let cwd = std::env::current_dir().map_err(|error| format!("current dir: {error}"))?;
        StateDir::from_env(&cwd).map_err(|error| error.to_string())
    }

    pub fn fail(error: impl Display) -> ExitCode {
        eprintln!("rexomp-next: {error}");
        ExitCode::FAILURE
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
            role: var("REXOMP_ROLE"),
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
}
