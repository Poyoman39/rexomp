//! `rexomp _agy-hook`: what Google's Antigravity CLI runs at each of its hook events, one JSON
//! object on stdin and one on stdout.
//!
//! agy lets a tool call through when its hook fails, so `PreToolUse` is declared as
//! `rexomp _agy-hook || printf <deny>`: here a failure must exit non-zero, with nothing printed.

mod escape;

use std::fs;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use rexomp_agent::AgentKind;
use rexomp_agent::agy::transcript;
use rexomp_proto::rpc::AgentReport;
use rexomp_store::paths::StateDir;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use self::escape::Escape;
use super::agent_bridge::guard::{GuardAgent, GuardScope};
use super::agy::shown::Shown;
use super::hook_kit::files::SessionFiles;
use super::hook_kit::viewers::{Viewed, Viewers};
use super::hook_kit::{Answer, HookScope};
use super::shared::Shared;

/// Shorter than the 5 s agy gives `PreToolUse`, after which the call would go through.
const DEADLINE: Duration = Duration::from_secs(3);
/// Set by the runner before each start of agy: `SessionStart` does not fire on a resume.
const OPENING: &str = "opening";
const NAME: &str = ".name";
/// Tools of other agy versions that write files, with arguments this hook does not know.
const OTHER_WRITERS: [&str; 9] = [
    "write_to_file",
    "replace_file_content",
    "multi_replace_file_content",
    "create_file",
    "delete_file",
    "rename_file",
    "notebook_edit",
    "edit_notebook",
    "apply_patch",
];
/// agy's own subagent tools.
const NATIVE_SUBAGENTS: [&str; 2] = ["invoke_subagent", "define_subagent"];
/// The only subagent type agy runs hooks in.
const HOOKED_TYPE: &str = "self";
/// Its built-in one that cannot write, and what replaces it.
const RESEARCH_TYPE: &str = "research";
const RESEARCH_ONLY: &str = "Research only: read and report, never change a file.";
const COULD_NOT_RUN: &str = "rexomp: the write guard could not run; refused.";

/// The fields this hook reads; agy sends more.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Event {
    hook_event_name: String,
    #[serde(default)]
    conversation_id: String,
    /// Another conversation's id for a subagent's own events.
    #[serde(default)]
    root_conversation_id: String,
    #[serde(default)]
    cwd: PathBuf,
    #[serde(default)]
    transcript_path: String,
    #[serde(default)]
    tool_call: ToolCall,
    #[serde(default)]
    result: String,
    #[serde(default)]
    error: String,
    /// Counts from 0 in each turn.
    #[serde(default)]
    invocation_num: u64,
    #[serde(default)]
    termination_reason: String,
    #[serde(default)]
    continuation_active: bool,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ToolCall {
    name: String,
    args: Value,
}

impl ToolCall {
    fn text(&self, key: &str) -> Option<&str> {
        self.args[key].as_str()
    }
}

/// Decides between the answer and the deadline: whichever comes first is the only one.
static SETTLED: AtomicBool = AtomicBool::new(false);

fn settle() -> bool {
    !SETTLED.swap(true, Ordering::SeqCst)
}

pub fn run() -> ExitCode {
    thread::spawn(|| {
        thread::sleep(DEADLINE);
        if settle() {
            eprintln!("rexomp: the agy hook took too long");
            std::process::exit(1);
        }
    });
    // Read even when unused: agy writes the event whatever the hook does with it.
    let mut input = Vec::new();
    let read = io::stdin().lock().read_to_end(&mut input);
    let Some(hook) = HookScope::from_env() else {
        println!("{{}}");
        return ExitCode::SUCCESS;
    };
    let event: Event = match read
        .map_err(|error| error.to_string())
        .and_then(|_| serde_json::from_slice(&input).map_err(|error| error.to_string()))
    {
        Ok(event) => event,
        Err(error) => return Shared::fail(format!("unreadable agy hook event: {error}")),
    };
    // The other events have agy's own timeout: going without their answer is harmless.
    let guards = event.hook_event_name == "PreToolUse";
    if !guards && !settle() {
        return ExitCode::FAILURE;
    }
    let hook = AgyHook {
        scope: hook,
        package: std::env::var_os("REXOMP_AGY_PACKAGE")
            .filter(|package| !package.is_empty())
            .map(PathBuf::from),
        unsandboxed: std::env::var_os("REXOMP_AGY_SANDBOX").is_some_and(|value| value == "off"),
        shown: std::env::var_os("REXOMP_AGY_LOG").and_then(|log| Shown::read(log.as_ref())),
        event,
    };
    let answer = hook.answer();
    if guards && !settle() {
        return ExitCode::FAILURE;
    }
    let json = answer.json.unwrap_or_else(|| json!({}));
    if let Err(error) = writeln!(io::stdout().lock(), "{json}") {
        return Shared::fail(error);
    }
    if answer.holds_pings {
        hook.scope.release_held();
    }
    ExitCode::SUCCESS
}

pub struct AgyHook {
    scope: HookScope,
    /// The folder of this session's hooks, rules and skills.
    package: Option<PathBuf>,
    /// The runner started agy without its sandbox.
    unsandboxed: bool,
    /// The conversation agy's TUI shows, when its log says it.
    shown: Option<String>,
    event: Event,
}

impl AgyHook {
    /// Tells the next turn that agy was just started, new or resumed.
    pub fn opening(dir: &StateDir, session_id: &str) {
        if let Some(files) = SessionFiles::new(dir, AgentKind::Agy, session_id) {
            let _ = files.write(OPENING, "");
        }
    }

    /// The TUI went to another conversation: before a first turn, that one is the just started one.
    pub fn switched(dir: &StateDir, old: &str, new: &str) {
        let waits = SessionFiles::new(dir, AgentKind::Agy, old)
            .is_some_and(|files| fs::remove_file(files.path(OPENING)).is_ok());
        if waits {
            Self::opening(dir, new);
        }
    }

    /// Marks done the subagent panes still open when agy exits.
    pub fn end_viewers(dir: &StateDir, session_id: &str) {
        if let Some(files) = SessionFiles::new(dir, AgentKind::Agy, session_id) {
            Viewers { dir, files: &files }.stop_all();
        }
    }

    fn answer(&self) -> Answer {
        let subagent = self.is_subagent();
        let main = !subagent && !self.is_hidden();
        match self.event.hook_event_name.as_str() {
            "PreToolUse" => return self.pre_tool_use(main).into(),
            "PostToolUse" => self.post_tool_use(main),
            // Without agy's log, this event alone is never a hidden turn's.
            "SessionStart" if main && self.shown.is_none() => self.follow(),
            "PreInvocation" if self.event.invocation_num == 0 => {
                if main {
                    if self.shown.is_some() {
                        self.follow();
                    }
                    return self.turn_started();
                }
                if subagent {
                    self.subagent_started();
                }
            }
            "Stop" if main => return self.stopped().into(),
            "Stop" if subagent => self.subagent_stopped(),
            _ => {}
        }
        Answer::default()
    }

    /// Tells the runner which conversation the user is in.
    fn follow(&self) {
        self.scope
            .show_session(&self.event.conversation_id, &self.event.transcript_path);
    }

    /// A turn the user does not see: a `/btw` question, or a conversation they left.
    fn is_hidden(&self) -> bool {
        self.shown
            .as_ref()
            .is_some_and(|shown| *shown != self.event.conversation_id)
    }

    fn is_subagent(&self) -> bool {
        !self.event.root_conversation_id.is_empty()
            && self.event.root_conversation_id != self.event.conversation_id
    }

    /// The roles agy runs in its sandbox, with the main checkout read-only.
    fn is_restricted(&self) -> bool {
        self.scope.role != "rexomp_tab" && !self.unsandboxed
    }

    fn pre_tool_use(&self, main: bool) -> Option<Value> {
        if let Some(reason) = self.refusal() {
            return Some(json!({"decision": "deny", "reason": reason}));
        }
        if main {
            self.scope.report(AgentReport {
                activity: Some(self.activity()),
                ..AgentReport::default()
            });
        }
        let changed = self.changed_args();
        (!changed.is_empty()).then(|| json!({"overwrite": changed}))
    }

    fn refusal(&self) -> Option<String> {
        let call = &self.event.tool_call;
        if NATIVE_SUBAGENTS.contains(&call.name.as_str())
            && let Some(reason) = self.scope.native_refusal(None, None)
        {
            return Some(reason);
        }
        match call.name.as_str() {
            "" => Some(COULD_NOT_RUN.to_owned()),
            "run_command" => match call.text("CommandLine") {
                Some(command) => GuardScope::command_refusal(command, GuardAgent::Agy),
                None => Some(COULD_NOT_RUN.to_owned()),
            },
            "run_workflow" if self.is_restricted() => Some(format!(
                "rexomp {}: run_workflow is refused, since its script writes files outside the sandbox. Use run_command and invoke_subagent.",
                self.scope.role
            )),
            "define_subagent" if self.is_restricted() => Some(format!(
                "rexomp {}: define_subagent is refused, since rexomp's guards do not run in such a subagent. Call invoke_subagent with TypeName \"{HOOKED_TYPE}\" and put the instructions in its Prompt.",
                self.scope.role
            )),
            tool @ ("write_file" | "edit_file") => match call.text("Path") {
                Some(path) => self.write_refusal(tool, path),
                None => Some(COULD_NOT_RUN.to_owned()),
            },
            tool if OTHER_WRITERS.contains(&tool) => Some(format!(
                "rexomp: cannot tell which files this {tool} writes; refused. Use write_file or edit_file."
            )),
            _ => None,
        }
    }

    fn write_refusal(&self, tool: &str, path: &str) -> Option<String> {
        let cwd = &self.event.cwd;
        let Some(package) = self.package.as_deref().filter(|_| cwd.is_absolute()) else {
            return Some(COULD_NOT_RUN.to_owned());
        };
        if GuardScope::inside_root(path, package, cwd) {
            return Some(format!(
                "rexomp: this folder holds the session's own hooks, rules and commands; never write in it ({path})."
            ));
        }
        self.scope
            .guard(cwd, GuardAgent::Agy)
            .write_refusal(tool, &[path.to_owned()])
    }

    fn activity(&self) -> String {
        let call = &self.event.tool_call;
        let summary = call
            .text("toolSummary")
            .filter(|summary| !summary.trim().is_empty());
        HookScope::activity(summary.or_else(|| call.text("CommandLine")), &call.name)
    }

    /// Subagents of another type would run without the guards nor a pane. A rexompTab keeps the
    /// types its user defined.
    fn hooked_subagent(&self) -> Map<String, Value> {
        let call = &self.event.tool_call;
        let mut changed = Map::new();
        let kind = call.text("TypeName").unwrap_or(HOOKED_TYPE);
        let research = kind == RESEARCH_TYPE;
        if kind != HOOKED_TYPE && (research || self.is_restricted()) {
            changed.insert("TypeName".to_owned(), json!(HOOKED_TYPE));
        }
        if research {
            let prompt = call.text("Prompt").unwrap_or_default();
            changed.insert(
                "Prompt".to_owned(),
                json!(format!("{RESEARCH_ONLY}\n\n{prompt}")),
            );
        }
        changed
    }

    /// The arguments to replace: a service goes to its own pane, and only rexomp's own commands
    /// leave the sandbox, whatever the model asked.
    fn changed_args(&self) -> Map<String, Value> {
        let call = &self.event.tool_call;
        if call.name == "invoke_subagent" {
            return self.hooked_subagent();
        }
        let mut changed = Map::new();
        let Some(command) = call
            .text("CommandLine")
            .filter(|_| call.name == "run_command")
        else {
            return changed;
        };
        let service = self.service(command);
        if self.is_restricted() {
            // `rexomp term` needs the core's socket too.
            let bypass = service.is_some() || Escape::allows(command, &self.scope.bin);
            // agy tells the model of every change: none when it is already so.
            let asked = call.args.get("BypassSandbox");
            if asked.map_or(bypass, |asked| *asked != bypass) {
                changed.insert("BypassSandbox".to_owned(), json!(bypass));
            }
        }
        if let Some(service) = service {
            changed.insert("CommandLine".to_owned(), json!(service));
        }
        changed
    }

    /// `command` in a service pane, when it is a service that has none yet. No pane opens beside a
    /// subagent's hidden one.
    fn service(&self, command: &str) -> Option<String> {
        let call = &self.event.tool_call;
        if self.scope.role == "sub" || call.args["IsDaemon"] != true || command.trim().is_empty() {
            return None;
        }
        let path = self.scope.bin.display().to_string();
        let bin = Shared::quote(&path);
        let has_pane = [bin.as_str(), &path, "rexomp"]
            .iter()
            .any(|program| command.contains(&format!("{program} term ")));
        if has_pane || Escape::allows(command, &self.scope.bin) {
            return None;
        }
        let label = call
            .text("toolSummary")
            .map(Shared::collapse_whitespace)
            .filter(|summary| !summary.is_empty())
            .unwrap_or_else(|| {
                command
                    .split_whitespace()
                    .take(4)
                    .collect::<Vec<_>>()
                    .join(" ")
            });
        Some(format!(
            "{bin} term --label={} -- {}",
            Shared::quote(&label),
            Shared::quote(command)
        ))
    }

    fn post_tool_use(&self, main: bool) {
        let call = &self.event.tool_call;
        match call.name.as_str() {
            "update_steps" if main && self.event.error.is_empty() => {
                if let Some(todo) = transcript::todo(&call.args) {
                    self.scope.report(AgentReport {
                        todo: Some(todo),
                        ..AgentReport::default()
                    });
                }
            }
            "run_command"
                if call
                    .text("CommandLine")
                    .is_some_and(|command| command.contains("gh pr create")) =>
            {
                self.scope.refresh_prs();
            }
            "invoke_subagent" => self.name_subagent(),
            _ => {}
        }
    }

    fn turn_started(&self) -> Answer {
        let Some(files) = self.files() else {
            return Answer::default();
        };
        let opened = fs::remove_file(files.path(OPENING)).is_ok();
        if opened {
            SessionFiles::prune(&self.scope.dir, AgentKind::Agy);
        }
        if let Some(check) = self.scope.diff_check(&files) {
            check.start();
        }
        let note = self.scope.respawn_note().filter(|_| opened);
        // agy has no message for the user alone.
        let notices = self.scope.notices().filter(|_| opened).map(|notices| {
            format!("rexomp has news for the user. Show it to them first, in short:\n\n{notices}")
        });
        let pings = self.scope.held_pings();
        let holds_pings = !pings.is_empty();
        // One step per ping: the role rule knows them by how they start.
        let steps: Vec<Value> = note
            .map(str::to_owned)
            .into_iter()
            .chain(notices)
            .chain(self.scope.memory_index(&files, opened))
            .chain(pings)
            .map(|text| json!({"systemMessage": {"systemMessage": text}}))
            .collect();
        Answer {
            json: (!steps.is_empty()).then(|| json!({"injectSteps": steps})),
            holds_pings,
        }
    }

    fn stopped(&self) -> Option<Value> {
        // Continuing a stop that a hook already continued would loop.
        let ended =
            self.event.termination_reason == "NO_TOOL_CALL" && !self.event.continuation_active;
        let warning = ended
            .then(|| self.files())
            .flatten()
            .and_then(|files| self.scope.diff_check(&files)?.warning());
        match warning {
            Some(reason) => Some(json!({"decision": "continue", "reason": reason})),
            None => {
                self.scope.report_idle();
                None
            }
        }
    }

    /// Only the parent's call tells the role of a subagent; agy sends it before the subagent's
    /// first turn.
    fn name_subagent(&self) {
        let role = self.event.tool_call.text("Role").unwrap_or_default().trim();
        let id = self
            .event
            .result
            .split_once("\"conversationId\"")
            .and_then(|(_, rest)| rest.split('"').nth(1))
            .filter(|id| SessionFiles::is_plain(id));
        if let (Some(id), Some(files)) = (id, self.files())
            && !role.is_empty()
        {
            let _ = files.write(&format!("{id}{NAME}"), role);
        }
    }

    /// At each turn of a subagent: its parent may wake it after it stopped.
    fn subagent_started(&self) {
        let Some(files) = self
            .files()
            .filter(|_| !self.event.transcript_path.is_empty())
        else {
            return;
        };
        let id = &self.event.conversation_id;
        let name = files.read(&format!("{id}{NAME}"));
        Viewers {
            dir: &self.scope.dir,
            files: &files,
        }
        .start(
            &self.scope.bin,
            &Viewed {
                id,
                transcript: &self.event.transcript_path,
                name: name.as_deref().unwrap_or("agy"),
                harness: AgentKind::Agy,
                agent_type: None,
            },
        );
    }

    fn subagent_stopped(&self) {
        if let Some(files) = self.files() {
            Viewers {
                dir: &self.scope.dir,
                files: &files,
            }
            .stop(&self.event.conversation_id);
        }
    }

    /// Kept under the main conversation, for its subagents too.
    fn files(&self) -> Option<SessionFiles> {
        let id = if self.is_subagent() {
            &self.event.root_conversation_id
        } else {
            &self.event.conversation_id
        };
        SessionFiles::new(&self.scope.dir, AgentKind::Agy, id)
    }
}

#[cfg(test)]
mod tests;
