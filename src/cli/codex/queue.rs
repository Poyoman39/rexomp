//! Codex's own queue: a ping leaves it with the turn it starts, whose hook marks it done.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rexomp_exec::{Cmd, Runner, System};
use rexomp_store::paths::StateDir;

use super::server::{Queued, Server};
use super::threads::Threads;
use crate::cli::codex_hook::CodexHook;
use crate::cli::current_session::CurrentSession;
use crate::cli::delivery::{self, Queue};

const QUEUE: Duration = Duration::from_secs(20);

pub(super) struct CodexQueue {
    pub(super) codex: PathBuf,
    pub(super) cwd: PathBuf,
    pub(super) thread: String,
    pub(super) dir: StateDir,
    pub(super) opened: SystemTime,
    pub(super) threads: Option<Threads>,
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
    fn started(&mut self, pid: u32) {
        if let Some(threads) = &mut self.threads {
            threads.started(pid);
        }
    }

    fn follow(&mut self, session: &CurrentSession) {
        self.thread.clone_from(&session.id);
    }

    /// Until the user writes in the other conversation, or in this one again.
    fn is_away(&self) -> bool {
        self.threads.as_ref().is_some_and(|threads| {
            let since = CodexHook::last_turn(&self.dir, &self.thread)
                .map_or(self.opened, |turn| turn.max(self.opened));
            threads.has_opened_another(&self.thread, since)
        })
    }

    fn folders(&self) -> Vec<PathBuf> {
        self.threads.iter().map(Threads::folder).collect()
    }

    fn is_news(file: &Path) -> bool {
        Threads::is_lock(file)
    }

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
