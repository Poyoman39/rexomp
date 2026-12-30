//! What `_codex-hook` and `_agy-hook` share: each event runs in its own process, reports to the core
//! and remembers the session in files.

pub mod diff;
pub mod files;
pub mod viewers;

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rexomp_agent::native::NATIVES_ENV;
use rexomp_agent::subagents::{NATIVE_REFUSAL_ENV, NO_NESTING};
use rexomp_client::core::CoreProcess;
use rexomp_exec::Detached;
use rexomp_proto::rpc::{AgentReport, Message, method};
use rexomp_store::paths::StateDir;
use serde_json::Value;

use self::diff::DiffCheck;
use self::files::SessionFiles;
use super::agent_bridge::guard::{GuardAgent, GuardScope};
use super::current_session::CurrentSession;
use super::mailbox::{Mailbox, Pane, Reader};
use super::shared::Shared;

const SEND: Duration = Duration::from_millis(50);
const INDEX_MAX: usize = 2048;
const ACTIVITY_MAX: usize = 60;
/// The memory index this session was last given.
const INDEX: &str = "index";

/// What a hook prints.
#[derive(Default)]
pub struct Answer {
    pub json: Option<Value>,
    /// The held pings are in `json`: they are delivered once it is written.
    pub holds_pings: bool,
}

impl From<Option<Value>> for Answer {
    fn from(json: Option<Value>) -> Answer {
        Answer {
            json,
            holds_pings: false,
        }
    }
}

/// The pane a hook runs for.
pub struct HookScope {
    pub role: String,
    pub dir: StateDir,
    pub block: String,
    pub bin: PathBuf,
    pub slug: Option<String>,
    pub parent: Option<String>,
    pub root: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub home: Option<PathBuf>,
    pub respawn_note: Option<String>,
    pub notices: Option<String>,
    /// Whose inboxes this pane delivers.
    pub reader: Reader,
    /// What a call of the harness's own subagent tool is answered, when it is off.
    pub native_refusal: Option<String>,
    /// The subagent types rexomp gave the harness ([`NATIVES_ENV`]), always allowed.
    pub natives: Value,
}

impl HookScope {
    pub fn from_env() -> Option<HookScope> {
        let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        let role = var("REXOMP_ROLE")?;
        Some(HookScope {
            reader: Reader::from_env(&role)?,
            native_refusal: var(NATIVE_REFUSAL_ENV),
            natives: var(NATIVES_ENV)
                .and_then(|types| serde_json::from_str(&types).ok())
                .unwrap_or_default(),
            role,
            dir: StateDir::new(var("REXOMP_STATE")?),
            block: var("REX_BLOCK")?,
            bin: CoreProcess::binary().ok()?,
            slug: var("REXOMP_SLUG"),
            parent: var("REXOMP_PARENT"),
            root: var("REXOMP_ROOT_PATH").map(PathBuf::from),
            config: var("REXOMP_CONFIG_DIR").map(PathBuf::from),
            home: std::env::home_dir(),
            respawn_note: var("REXOMP_RESPAWN_NOTE"),
            notices: var("REXOMP_NOTICES"),
        })
    }

    /// Tells the runner which conversation the TUI shows.
    pub fn show_session(&self, id: &str, transcript: impl Into<PathBuf>) {
        let current = CurrentSession {
            id: id.to_owned(),
            transcript: transcript.into(),
        };
        let _ = current.record(&self.dir, &self.block);
    }

    /// `None` for an agent without an inbox.
    pub fn mailbox(&self) -> Option<Mailbox> {
        Pane {
            dir: self.dir.clone(),
            reader: self.reader.clone(),
        }
        .mailbox()
    }

    /// Why the harness's own subagent tool may not start an `agent_type`, called by a subagent of
    /// type `caller` or by the agent itself.
    pub fn native_refusal(&self, caller: Option<&str>, agent_type: Option<&str>) -> Option<String> {
        let is_ours = |name: Option<&str>| name.is_some_and(|name| self.natives[name].is_object());
        if is_ours(caller) {
            return Some(NO_NESTING.to_owned());
        }
        self.native_refusal.clone().filter(|_| !is_ours(agent_type))
    }

    /// Whether `agent_type` is a type rexomp gave the harness without the right to write.
    pub fn is_read_only(&self, agent_type: &str) -> bool {
        self.natives[agent_type]["write"] == false
    }

    pub fn guard(&self, cwd: &Path, agent: GuardAgent) -> GuardScope {
        GuardScope {
            role: self.role.clone(),
            root: self.root.clone(),
            memory: self.dir.memory(),
            cwd: cwd.to_owned(),
            slug: self.slug.clone(),
            parent: self.parent.clone(),
            config: self.config.clone(),
            home: self.home.clone(),
            agent,
        }
    }

    /// For a rexompTab that was reopened.
    pub fn respawn_note(&self) -> Option<&str> {
        self.respawn_note
            .as_deref()
            .filter(|_| self.role == "rexomp_tab")
    }

    /// What the master shows the user when it opens.
    pub fn notices(&self) -> Option<&str> {
        self.notices.as_deref().filter(|_| self.role == "master")
    }

    /// The first line of `command`, or `tool` without one, short enough for a status line.
    pub fn activity(command: Option<&str>, tool: &str) -> String {
        let line = command
            .and_then(|command| command.lines().find(|line| !line.trim().is_empty()))
            .map(Shared::collapse_whitespace);
        match line {
            Some(line) => match line.char_indices().nth(ACTIVITY_MAX) {
                Some((at, _)) => format!("{}…", &line[..at]),
                None => line,
            },
            None => tool.to_owned(),
        }
    }

    pub fn refresh_prs(&self) {
        let Some(root) = &self.root else {
            return;
        };
        if self.dir.create().is_ok() {
            let _ = Detached::spawn(
                &self.bin,
                ["_pr-refresh"],
                &[],
                root,
                &self.dir.logs().join("pr-refresh.log"),
            );
        }
    }

    pub fn held_pings(&self) -> Vec<String> {
        self.mailbox()
            .map(|mailbox| mailbox.held())
            .unwrap_or_default()
    }

    pub fn release_held(&self) {
        if let Some(mailbox) = self.mailbox() {
            let _ = mailbox.release_held();
        }
    }

    /// The master's memory index when it changed since this session last got it, or `anyway`.
    pub fn memory_index(&self, files: &SessionFiles, anyway: bool) -> Option<String> {
        if self.role != "master" {
            return None;
        }
        let index =
            Self::cap_index(std::fs::read_to_string(self.dir.memory().join("README.md")).ok()?);
        if files.read(INDEX).as_deref() == Some(index.as_str()) {
            if !anyway {
                return None;
            }
        } else {
            files.write(INDEX, &index).ok()?;
        }
        Some(format!("rexomp memory index, updated:\n\n{index}"))
    }

    fn cap_index(mut index: String) -> String {
        if index.len() > INDEX_MAX {
            let end = index.floor_char_boundary(INDEX_MAX);
            index.truncate(index[..end].rfind('\n').unwrap_or(end));
            index.push_str("\n… (index truncated; read README.md in the memory dir)");
        }
        index
    }

    /// The check of the main checkout, for the roles that must not change it.
    pub fn diff_check<'a>(&'a self, files: &'a SessionFiles) -> Option<DiffCheck<'a>> {
        let root = self.root.as_deref().filter(|_| {
            matches!(
                self.role.as_str(),
                "ask" | "trigger" | "setup" | "dashboard"
            )
        })?;
        Some(DiffCheck {
            role: &self.role,
            root,
            files,
        })
    }

    pub fn report_idle(&self) {
        self.report(AgentReport {
            state: Some("idle".to_owned()),
            activity: Some(String::new()),
            ..AgentReport::default()
        });
    }

    /// Sent without a handshake, whose answer a busy core could delay; lost when no core listens.
    pub fn report(&self, fields: AgentReport) {
        let report = AgentReport {
            block: self.block.clone(),
            role: Some(self.role.clone()),
            slug: self.slug.clone(),
            ..fields
        };
        let line = Message::notification(method::AGENT_REPORT, report).line();
        if let Ok(mut stream) = UnixStream::connect(self.dir.socket()) {
            let _ = stream
                .set_write_timeout(Some(SEND))
                .and_then(|()| stream.write_all(line.as_bytes()));
        }
    }
}

#[cfg(test)]
pub mod testing;

#[cfg(test)]
mod tests {
    use super::{HookScope, INDEX_MAX};

    #[test]
    fn a_long_index_is_cut_at_a_line() {
        let line = format!("- {}\n", "é".repeat(100));
        let capped = HookScope::cap_index(line.repeat(20));
        assert!(capped.len() < INDEX_MAX + 80);
        assert!(capped.contains("é\n… (index truncated"));
        assert_eq!(HookScope::cap_index(line.clone()), line);
        assert!(HookScope::cap_index("é".repeat(2000)).contains("é\n… (index"));
    }
}
