//! `rexomp _codex-hook`: what Codex runs at each of its hook events, one JSON object on stdin and
//! at most one on stdout. It does for Codex what `claude-mod/` does for Claude Code.

pub mod command;
mod patch;

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rexomp_agent::AgentKind;
use rexomp_proto::rpc::AgentReport;
use rexomp_store::inbox::Inbox;
use rexomp_store::paths::StateDir;
use serde::Deserialize;
use serde_json::{Value, json};

use self::command::RxCommand;
use self::patch::Patch;
use super::agent_bridge::guard::{GuardAgent, GuardScope};
use super::hook_kit::files::SessionFiles;
use super::hook_kit::viewers::Viewers;
use super::hook_kit::{Answer, HookScope};
use super::shared::Shared;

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

pub struct CodexHook {
    scope: HookScope,
    event: Event,
}

pub fn run() -> ExitCode {
    // Read even when unused: Codex writes the event whatever the hook does with it.
    let mut input = Vec::new();
    let read = io::stdin().lock().read_to_end(&mut input);
    let Some(scope) = HookScope::from_env() else {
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
        hook.scope.release_held();
    }
    ExitCode::SUCCESS
}

impl CodexHook {
    /// Marks done the subagent panes still open when Codex exits.
    pub fn end_viewers(dir: &StateDir, session_id: &str) {
        if let Some(files) = SessionFiles::new(dir, AgentKind::Codex, session_id) {
            Viewers { dir, files: &files }.stop_all();
        }
    }

    /// Records the role prompt Codex starts with. Codex gives it to a new session only: a resumed
    /// one keeps its first, so the hook tells it what changed.
    pub fn record_prompt(dir: &StateDir, session_id: &str, prompt: &str, new: bool) {
        if let Some(files) = SessionFiles::new(dir, AgentKind::Codex, session_id) {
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
                self.scope.report_idle();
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
            self.scope.report(AgentReport {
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
        self.scope
            .guard(cwd, GuardAgent::Codex)
            .write_refusal(tool, &paths)
    }

    /// Codex's Bash calls carry no description: the start of the command stands for it.
    fn activity(&self) -> String {
        let command = (self.event.tool_name == "Bash")
            .then(|| self.event.tool_input["command"].as_str())
            .flatten();
        HookScope::activity(command, &self.event.tool_name)
    }

    fn post_tool_use(&self, main: bool) {
        let input = &self.event.tool_input;
        match self.event.tool_name.as_str() {
            "update_plan" if main => {
                if let Some(todo) = Self::todo(input) {
                    self.scope.report(AgentReport {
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
                self.scope.refresh_prs();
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

    fn prompt_submitted(&self) -> Answer {
        self.scope.report(AgentReport {
            state: Some("working".to_owned()),
            ..AgentReport::default()
        });
        self.start_diff_check();
        self.finish_ping();
        let command = RxCommand::parse(&self.event.prompt).and_then(|command| command.context());
        let held = self.scope.held_pings();
        let holds_pings = !held.is_empty();
        let held = holds_pings.then(|| held.join("\n\n"));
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

    fn session_started(&self) -> Option<Value> {
        SessionFiles::prune(&self.scope.dir, AgentKind::Codex);
        self.start_diff_check();
        // Codex sends this event again after a compaction or a clear.
        let opened = matches!(self.event.source.as_deref(), Some("startup" | "resume"));
        let note = self
            .scope
            .respawn_note()
            .filter(|_| opened)
            .map(str::to_owned);
        let notices = self.scope.notices().filter(|_| opened);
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

    fn memory_index(&self, anyway: bool) -> Option<String> {
        self.scope.memory_index(&self.files()?, anyway)
    }

    fn stopped(&self) -> Option<Value> {
        // Blocking a stop that a block already continued would loop.
        let warning = (!self.event.stop_hook_active)
            .then(|| self.files())
            .flatten()
            .and_then(|files| self.scope.diff_check(&files)?.warning());
        match warning {
            Some(reason) => Some(json!({"decision": "block", "reason": reason})),
            None => {
                self.scope.report_idle();
                None
            }
        }
    }

    fn start_diff_check(&self) {
        if let Some(files) = self.files()
            && let Some(check) = self.scope.diff_check(&files)
        {
            check.start();
        }
    }

    fn subagent_started(&self) {
        let (Some(id), Some(transcript), Some(files)) = (
            &self.event.agent_id,
            &self.event.transcript_path,
            self.files(),
        ) else {
            return;
        };
        let name = Self::subagent_name(Path::new(transcript));
        let kind = self.event.agent_type.as_deref().unwrap_or(id);
        Viewers {
            dir: &self.scope.dir,
            files: &files,
        }
        .start(
            &self.scope.bin,
            id,
            transcript,
            name.as_deref().unwrap_or(kind),
        );
    }

    /// The task name the parent gave (`/root/<name>`), else the nickname Codex picked.
    fn subagent_name(transcript: &Path) -> Option<String> {
        let mut line = String::new();
        BufReader::new(File::open(transcript).ok()?)
            .read_line(&mut line)
            .ok()?;
        let meta: Value = serde_json::from_str(&line).ok()?;
        let payload = &meta["payload"];
        payload["agent_path"]
            .as_str()
            .and_then(|path| path.rsplit('/').next())
            .or_else(|| payload["agent_nickname"].as_str())
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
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
        SessionFiles::new(&self.scope.dir, AgentKind::Codex, &self.event.session_id)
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
}

#[cfg(test)]
mod tests;
