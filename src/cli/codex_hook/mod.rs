//! `rexomp _codex-hook`: what Codex runs at each of its hook events, one JSON object on stdin and
//! at most one on stdout. It does for Codex what `claude-mod/` does for Claude Code.

pub mod command;
mod diff;
mod files;
mod patch;
mod viewers;

use std::collections::HashSet;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use rexomp_client::core::CoreProcess;
use rexomp_exec::Detached;
use rexomp_proto::rpc::{AgentReport, Message, method};
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;
use serde::Deserialize;
use serde_json::{Value, json};

use self::command::RxCommand;
use self::diff::DiffCheck;
use self::files::SessionFiles;
use self::patch::Patch;
use self::viewers::Viewers;
use super::agent_bridge::guard::{GuardAgent, GuardScope};
use super::shared::Shared;

const SEND: Duration = Duration::from_millis(50);
const INDEX_MAX: usize = 2048;
const ACTIVITY_MAX: usize = 60;
/// The memory index this session was last given.
const INDEX: &str = "index";
/// The role prompt this session was last given, and the one its running Codex was started with.
const PROMPT: &str = "prompt";
const NEXT_PROMPT: &str = "prompt.next";

/// The fields this hook reads; Codex sends more.
#[derive(Deserialize)]
struct Event {
    hook_event_name: String,
    #[serde(default)]
    session_id: String,
    #[serde(default)]
    cwd: Option<PathBuf>,
    #[serde(default)]
    transcript_path: Option<String>,
    /// Set for a subagent's own events.
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    agent_type: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    prompt: String,
    #[serde(default)]
    tool_name: String,
    #[serde(default)]
    tool_input: Value,
    #[serde(default)]
    stop_hook_active: bool,
}

struct Scope {
    role: String,
    dir: StateDir,
    block: String,
    bin: PathBuf,
    slug: Option<String>,
    parent: Option<String>,
    root: Option<PathBuf>,
    config: Option<PathBuf>,
    home: Option<PathBuf>,
    respawn_note: Option<String>,
    notices: Option<String>,
}

impl Scope {
    fn from_env() -> Option<Scope> {
        let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        Some(Scope {
            role: var("REXOMP_ROLE")?,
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

    fn inbox(&self) -> Option<InboxTarget> {
        match (self.role.as_str(), &self.slug) {
            ("master", _) => Some(InboxTarget::Masters),
            ("rexomp_tab", Some(slug)) => Some(InboxTarget::Tab(slug.clone())),
            _ => None,
        }
    }

    /// The main checkout, for the roles that must not change it.
    fn watched_root(&self) -> Option<&Path> {
        self.root.as_deref().filter(|_| {
            matches!(
                self.role.as_str(),
                "ask" | "trigger" | "setup" | "dashboard"
            )
        })
    }
}

#[derive(Default)]
struct Answer {
    json: Option<Value>,
    /// The held pings are in `json`: they are delivered once it is written.
    holds_pings: bool,
}

impl From<Option<Value>> for Answer {
    fn from(json: Option<Value>) -> Answer {
        Answer {
            json,
            holds_pings: false,
        }
    }
}

pub struct CodexHook {
    scope: Scope,
    event: Event,
}

pub fn run() -> ExitCode {
    // Read even when unused: Codex writes the event whatever the hook does with it.
    let mut input = Vec::new();
    let read = io::stdin().lock().read_to_end(&mut input);
    let Some(scope) = Scope::from_env() else {
        return ExitCode::SUCCESS;
    };
    // The event's name is unknown here. A failure blocks a tool call (`onFailure = "block"`) and
    // nothing else.
    let event = match read
        .map_err(|error| error.to_string())
        .and_then(|_| serde_json::from_slice(&input).map_err(|error| error.to_string()))
    {
        Ok(event) => event,
        Err(error) => return Shared::fail(format!("unreadable Codex hook event: {error}")),
    };
    let hook = CodexHook { scope, event };
    let answer = hook.answer();
    if let Some(json) = &answer.json
        && let Err(error) = writeln!(io::stdout().lock(), "{json}")
    {
        return Shared::fail(error);
    }
    if answer.holds_pings {
        hook.release_held();
    }
    ExitCode::SUCCESS
}

impl CodexHook {
    /// Marks done the subagent panes still open when Codex exits.
    pub fn end_viewers(dir: &StateDir, session_id: &str) {
        if let Some(files) = SessionFiles::new(dir, session_id) {
            Viewers { dir, files: &files }.stop_all();
        }
    }

    /// Records the role prompt Codex starts with. Codex gives it to a new session only: a resumed
    /// one keeps its first, so the hook tells it what changed.
    pub fn record_prompt(dir: &StateDir, session_id: &str, prompt: &str, new: bool) {
        if let Some(files) = SessionFiles::new(dir, session_id) {
            let _ = files.write(NEXT_PROMPT, prompt);
            if new {
                let _ = files.write(PROMPT, prompt);
            }
        }
    }

    fn answer(&self) -> Answer {
        let main = self.event.agent_id.is_none();
        match self.event.hook_event_name.as_str() {
            "PreToolUse" => self.pre_tool_use(main).into(),
            "PostToolUse" => {
                self.post_tool_use(main);
                Answer::default()
            }
            "UserPromptSubmit" if main => self.prompt_submitted(),
            "SessionStart" => self.session_started().into(),
            "Stop" => self.stopped().into(),
            "Interrupt" => {
                self.report_idle();
                Answer::default()
            }
            "SubagentStart" => {
                self.subagent_started();
                Answer::default()
            }
            "SubagentStop" => {
                self.subagent_stopped();
                Answer::default()
            }
            _ => Answer::default(),
        }
    }

    fn pre_tool_use(&self, main: bool) -> Option<Value> {
        if let Some(reason) = self.refusal() {
            return Some(json!({"hookSpecificOutput": {
                "hookEventName": "PreToolUse",
                "permissionDecision": "deny",
                "permissionDecisionReason": reason,
            }}));
        }
        if main {
            self.report(AgentReport {
                activity: Some(self.activity()),
                ..AgentReport::default()
            });
        }
        None
    }

    fn refusal(&self) -> Option<String> {
        let tool = self.event.tool_name.as_str();
        if !matches!(tool, "Bash" | "apply_patch") {
            return None;
        }
        let (Some(command), Some(cwd)) =
            (self.event.tool_input["command"].as_str(), &self.event.cwd)
        else {
            return Some("rexomp: the write guard could not run; refused.".to_owned());
        };
        if tool == "Bash" {
            return GuardScope::command_refusal(command, GuardAgent::Codex);
        }
        let paths = Patch::paths(command, cwd);
        if paths.is_empty() {
            return Some(format!(
                "rexomp: cannot tell which files this {tool} writes; refused."
            ));
        }
        let scope = &self.scope;
        GuardScope {
            role: scope.role.clone(),
            root: scope.root.clone(),
            memory: scope.dir.memory(),
            cwd: cwd.clone(),
            slug: scope.slug.clone(),
            parent: scope.parent.clone(),
            config: scope.config.clone(),
            home: scope.home.clone(),
            agent: GuardAgent::Codex,
        }
        .write_refusal(tool, &paths)
    }

    /// Codex's Bash calls carry no description: the start of the command stands for it.
    fn activity(&self) -> String {
        let line = (self.event.tool_name == "Bash")
            .then(|| self.event.tool_input["command"].as_str())
            .flatten()
            .and_then(|command| command.lines().find(|line| !line.trim().is_empty()))
            .map(Shared::collapse_whitespace);
        match line {
            Some(line) => match line.char_indices().nth(ACTIVITY_MAX) {
                Some((at, _)) => format!("{}…", &line[..at]),
                None => line,
            },
            None => self.event.tool_name.clone(),
        }
    }

    fn post_tool_use(&self, main: bool) {
        let input = &self.event.tool_input;
        match self.event.tool_name.as_str() {
            "update_plan" if main => {
                if let Some(todo) = Self::todo(input) {
                    self.report(AgentReport {
                        todo: Some(todo),
                        ..AgentReport::default()
                    });
                }
            }
            "Bash"
                if input["command"]
                    .as_str()
                    .is_some_and(|command| command.contains("gh pr create")) =>
            {
                self.refresh_prs();
            }
            _ => {}
        }
    }

    fn todo(input: &Value) -> Option<Value> {
        let tasks: Vec<Value> = input["plan"]
            .as_array()?
            .iter()
            .map(|item| json!({"content": item["step"], "status": item["status"]}))
            .collect();
        Some(json!({"phases": [{"name": "Tasks", "tasks": tasks}]}))
    }

    fn refresh_prs(&self) {
        let Some(root) = &self.scope.root else {
            return;
        };
        if self.scope.dir.create().is_ok() {
            let _ = Detached::spawn(
                &self.scope.bin,
                ["_pr-refresh"],
                &[],
                root,
                &self.scope.dir.logs().join("pr-refresh.log"),
            );
        }
    }

    fn prompt_submitted(&self) -> Answer {
        self.report(AgentReport {
            state: Some("working".to_owned()),
            ..AgentReport::default()
        });
        self.start_diff_check();
        self.finish_ping();
        let command = RxCommand::parse(&self.event.prompt).and_then(|command| command.context());
        let held = self.held_pings();
        let holds_pings = held.is_some();
        Answer {
            json: self.context([command, held, self.memory_index(false)]),
            holds_pings,
        }
    }

    /// A queued ping is delivered once its turn starts. Codex keeps its queue across a restart, so
    /// it may be back in `new/` by then.
    fn finish_ping(&self) {
        let Some(id) = self
            .event
            .prompt
            .trim_start()
            .strip_prefix("REXOMP-PING ")
            .and_then(|rest| rest.split_whitespace().next())
        else {
            return;
        };
        let Some(target) = self.scope.inbox() else {
            return;
        };
        let (dir, block) = (&self.scope.dir, &self.scope.block);
        let listed = |ids: Vec<String>| ids.iter().any(|known| known == id);
        if Inbox::pending_in(dir, &target).is_ok_and(listed) {
            let _ = Inbox::claim_in(dir, &target, block, id);
        }
        if Inbox::claimed_by_in(dir, &target, block).is_ok_and(listed) {
            let _ = Inbox::done_in(dir, &target, block, id);
        }
    }

    fn held_pings(&self) -> Option<String> {
        let target = self.scope.inbox()?;
        let memory = self.scope.dir.memory();
        let tab = matches!(target, InboxTarget::Tab(_));
        let texts: Vec<String> = Inbox::held_in(&self.scope.dir, &target, &self.scope.block)
            .ok()?
            .iter()
            .map(|message| message.ping_text(&memory, tab))
            .collect();
        (!texts.is_empty()).then(|| texts.join("\n\n"))
    }

    fn release_held(&self) {
        if let Some(target) = self.scope.inbox() {
            let _ = Inbox::release_held_in(&self.scope.dir, &target, &self.scope.block);
        }
    }

    fn session_started(&self) -> Option<Value> {
        SessionFiles::prune(&self.scope.dir);
        self.start_diff_check();
        // Codex sends this event again after a compaction or a clear.
        let opened = matches!(self.event.source.as_deref(), Some("startup" | "resume"));
        let note = self
            .scope
            .respawn_note
            .clone()
            .filter(|_| opened && self.scope.role == "rexomp_tab");
        let notices = self
            .scope
            .notices
            .as_deref()
            .filter(|_| opened && self.scope.role == "master");
        let context = self.context([self.prompt_update(opened), self.memory_index(true), note]);
        let Some(notices) = notices else {
            return context;
        };
        let mut answer = context.unwrap_or_else(|| json!({}));
        answer["systemMessage"] = json!(notices);
        Some(answer)
    }

    /// The lines of the role prompt a resumed session never got. A compaction rebuilds the whole
    /// prompt, so nothing is missing then.
    fn prompt_update(&self, opened: bool) -> Option<String> {
        let files = self.files()?;
        let next = files.read(NEXT_PROMPT)?;
        let given = files.read(PROMPT).unwrap_or_default();
        if given == next {
            return None;
        }
        files.write(PROMPT, &next).ok()?;
        let known: HashSet<&str> = given.lines().collect();
        let changed: Vec<&str> = next.lines().filter(|line| !known.contains(line)).collect();
        (opened && !changed.is_empty()).then(|| {
            format!(
                "rexomp: your role instructions changed since you got them. These lines are new or replace their earlier version:\n\n{}",
                changed.join("\n")
            )
        })
    }

    /// The master's memory index when it changed since this session last got it, or `anyway`.
    fn memory_index(&self, anyway: bool) -> Option<String> {
        if self.scope.role != "master" {
            return None;
        }
        let index = Self::cap_index(
            std::fs::read_to_string(self.scope.dir.memory().join("README.md")).ok()?,
        );
        let files = self.files()?;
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

    fn stopped(&self) -> Option<Value> {
        // Blocking a stop that a block already continued would loop.
        let warning = (!self.event.stop_hook_active)
            .then(|| self.with_diff_check(|check| check.warning()))
            .flatten()
            .flatten();
        match warning {
            Some(reason) => Some(json!({"decision": "block", "reason": reason})),
            None => {
                self.report_idle();
                None
            }
        }
    }

    fn start_diff_check(&self) {
        self.with_diff_check(|check| check.start());
    }

    fn with_diff_check<T>(&self, run: impl FnOnce(&DiffCheck<'_>) -> T) -> Option<T> {
        let root = self.scope.watched_root()?;
        let files = self.files()?;
        Some(run(&DiffCheck {
            role: &self.scope.role,
            root,
            files: &files,
        }))
    }

    fn subagent_started(&self) {
        let (Some(id), Some(transcript), Some(files)) = (
            &self.event.agent_id,
            &self.event.transcript_path,
            self.files(),
        ) else {
            return;
        };
        let kind = self.event.agent_type.as_deref().unwrap_or(id);
        Viewers {
            dir: &self.scope.dir,
            files: &files,
        }
        .start(&self.scope.bin, id, transcript, kind);
    }

    fn subagent_stopped(&self) {
        if let (Some(id), Some(files)) = (&self.event.agent_id, self.files()) {
            Viewers {
                dir: &self.scope.dir,
                files: &files,
            }
            .stop(id);
        }
    }

    fn files(&self) -> Option<SessionFiles> {
        SessionFiles::new(&self.scope.dir, &self.event.session_id)
    }

    fn context<const N: usize>(&self, parts: [Option<String>; N]) -> Option<Value> {
        let text = parts.into_iter().flatten().collect::<Vec<_>>().join("\n\n");
        (!text.is_empty()).then(|| {
            json!({"hookSpecificOutput": {
                "hookEventName": self.event.hook_event_name,
                "additionalContext": text,
            }})
        })
    }

    fn report_idle(&self) {
        self.report(AgentReport {
            state: Some("idle".to_owned()),
            activity: Some(String::new()),
            ..AgentReport::default()
        });
    }

    /// Sent without a handshake, whose answer a busy core could delay; lost when no core listens.
    fn report(&self, fields: AgentReport) {
        let report = AgentReport {
            block: self.scope.block.clone(),
            role: Some(self.scope.role.clone()),
            slug: self.scope.slug.clone(),
            ..fields
        };
        let line = Message::notification(method::AGENT_REPORT, report).line();
        if let Ok(mut stream) = UnixStream::connect(self.scope.dir.socket()) {
            let _ = stream
                .set_write_timeout(Some(SEND))
                .and_then(|()| stream.write_all(line.as_bytes()));
        }
    }
}

#[cfg(test)]
mod tests;
