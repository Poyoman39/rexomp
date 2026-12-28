//! Codex's own queue: a ping leaves it with the turn it starts, whose hook marks it done.

use std::path::PathBuf;
use std::time::Duration;

use rexomp_exec::{Cmd, Runner, System};

use super::server::{Queued, Server};
use crate::cli::delivery::{self, Queue};

const QUEUE: Duration = Duration::from_secs(20);

pub(super) struct CodexQueue {
    pub(super) codex: PathBuf,
    pub(super) cwd: PathBuf,
    pub(super) thread: String,
}

impl CodexQueue {
    fn server(&self) -> Result<Server, String> {
        Server::launch(&self.codex, &[], &self.cwd)
    }

    pub(super) fn withdraw_with(server: &mut Server, thread: &str) -> Result<Vec<String>, String> {
        server
            .queued(thread)?
            .into_iter()
            .filter(|item| delivery::is_ours(&item.text))
            .map(|Queued { id, text }| server.unqueue(thread, &id).map(|()| text))
            .collect()
    }
}

impl Queue for CodexQueue {
    /// Not through [`Server`]: when Codex's shared server runs, only `codex queue` goes to it.
    fn send(&self, text: &str) -> Result<(), String> {
        let cmd = Cmd::new(&self.codex, QUEUE)
            .args(["queue", "--thread", &self.thread])
            .arg(format!("--message={text}"))
            .cwd(&self.cwd);
        match System.run(&cmd) {
            Ok(output) if output.success() => Ok(()),
            Ok(output) => Err(format!("codex queue: {}", output.stderr.trim())),
            Err(error) => Err(error.to_string()),
        }
    }

    fn has(&self, start: &str) -> bool {
        self.server()
            .and_then(|mut server| server.queued(&self.thread))
            .is_ok_and(|items| items.iter().any(|item| item.text.starts_with(start)))
    }

    fn withdraw(&self) -> Result<Vec<String>, String> {
        Self::withdraw_with(&mut self.server()?, &self.thread)
    }
}
