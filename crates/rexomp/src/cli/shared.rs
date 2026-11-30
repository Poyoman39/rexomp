use std::fmt::Display;
use std::process::ExitCode;

use rexomp_domain::ops::{ClientInfo, ClientKind};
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
}
