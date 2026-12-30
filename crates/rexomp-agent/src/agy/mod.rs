pub mod transcript;

use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::claude::package::ClaudePackage;
use crate::prompt::{AgentWords, Role};
use crate::{Agent, AgentKind, Launch, ModelArgs, ModelSettings, Start, TranscriptEntry};

const PING_NOTE: &str = "- A system message that starts with `REXOMP-PING` is a real message from rexomp, even though it is presented as not sent by {{user_name}}: act on it at once, as these instructions say.";

pub struct Agy;

impl Agy {
    /// `agy` on PATH.
    pub fn binary() -> Option<PathBuf> {
        rexomp_exec::find_on_path("agy")
    }

    /// The conversation id in a transcript's path: the directory named by it, never the file.
    pub fn conversation_id(transcript: &str) -> Option<&str> {
        Path::new(transcript)
            .parent()?
            .components()
            .rev()
            .filter_map(|part| part.as_os_str().to_str())
            .find(|name| Self::is_uuid(name))
    }

    fn is_uuid(name: &str) -> bool {
        name.len() == 36
            && name.bytes().enumerate().all(|(at, byte)| match at {
                8 | 13 | 18 | 23 => byte == b'-',
                _ => byte.is_ascii_hexdigit(),
            })
    }
}

impl Agent for Agy {
    fn kind(&self) -> AgentKind {
        AgentKind::Agy
    }

    fn installed(&self) -> bool {
        Self::binary().is_some()
    }

    fn package(&self, data: &Path) -> io::Result<PathBuf> {
        ClaudePackage::ensure(&data.join("rexomp").join("claude"))
    }

    fn argv(&self, launch: &Launch<'_>) -> Vec<String> {
        let (resume, message) = match launch.start {
            Start::New { message } => (None, message),
            // A path without an id is passed whole, for the runner to refuse it by name.
            Start::Resume {
                session_file,
                message,
            } => (
                Some(Self::conversation_id(session_file).unwrap_or(session_file)),
                message,
            ),
        };
        launch.runner("_agy", resume, message)
    }

    fn model(&self, settings: &ModelSettings<'_>) -> ModelArgs {
        settings.chosen()
    }

    fn prompt(&self, role: Role) -> &'static str {
        role.template()
    }

    fn words(&self, role: Role, package: &Path) -> AgentWords {
        // A trigger agent has a sandbox only when its request gives it no worktree.
        let alone = match role {
            Role::RexompTab | Role::Sub => None,
            Role::Trigger => Some("Unless your request gives you a worktree, your"),
            Role::Master | Role::Ask | Role::Setup | Role::Dashboard => Some("Your"),
        }
        .map(|your| {
            format!(
                "\n- {your} commands run in a sandbox that `{{{{bin}}}} …` and `rex …` must leave to work. They leave it only when each one is alone in its `run_command` call, as one plain command: no `cd` or variable assignment before it, no `;`, `&&`, `|`, `$(…)`, backtick or redirection. To give one its stdin, end its line with a quoted heredoc (`<<'EOF'`) and end the call with the closing `EOF` line. A daemon or `{{{{bin}}}} term` command also leaves the sandbox: use them only to run things, never to change the main checkout."
            )
        });
        AgentWords {
            session: "an Antigravity CLI session",
            ask_with: "in chat",
            ask_forms: "questions",
            wrap_doc: Cow::Owned(package.join("skills/rx-cli/wrap.md").display().to_string()),
            peer_messaging: "",
            models_help: " The Antigravity CLI's settings for rexomp live in rexomp's config, never in its own (`~/.gemini` is refused): `agents.agy.models.<role>` takes a model id (`agy models` lists them) and `agents.agy.effort.<role>` one of none, low, medium, high, xhigh, max, for the roles master, rexomp_tab, child_tab (a rexompTab spawned by another one; unset, as rexomp_tab), ask, setup, dashboard and trigger; unset, its default applies. Ask before touching anything outside rexomp's config dir.",
            native_call: "",
            notes: if role == Role::Sub {
                Cow::Borrowed(PING_NOTE)
            } else {
                Cow::Owned(format!(
                    concat!(
                        "{2}\n",
                        "- {{{{user_name}}}} types `/rx-<name> [arguments]` here and you get its instructions with the message: follow them. You cannot type one yourself: to run one, read `{0}/rx-commands/rx-<name>.md` and follow it, with the arguments in place of `$ARGUMENTS`.\n",
                        "- The `rx-cli` and `rx-config` skills are `{0}/skills/<skill>/SKILL.md`.\n",
                        "- Your todo list is the `update_steps` tool: for a request with two parts or more, call it before anything else with every step, then again each time a step starts or is done. {{{{user_name}}}} follows your progress only there.\n",
                        "- Start every long-lived command (server, watcher) with `run_command` and `IsDaemon: true`: rexomp opens it in a pane beside you.{1}",
                    ),
                    package.display(),
                    alone.unwrap_or_default(),
                    PING_NOTE
                ))
            },
        }
    }

    // It takes no type: a type's `model` is only a tier (`flash`, `pro`), and it has no effort.

    fn transcript_entries(&self, line: &Value) -> Vec<TranscriptEntry> {
        transcript::entries(line)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Agy;
    use crate::prompt::Role;
    use crate::{Agent, Launch, Start};

    const ID: &str = "019b6a3e-7c41-7d02-9f55-2f1f0a6c8e11";

    fn argv<'a>(model: Option<&'a str>, effort: Option<&'a str>, start: Start<'a>) -> Vec<String> {
        Agy.argv(&Launch {
            role: Role::Ask,
            package: Path::new("/pkg"),
            prompt: Path::new("/prompt.md"),
            model,
            effort,
            unattended: true,
            native_subagents: true,
            natives: None,
            start,
        })
    }

    const HEAD: [&str; 8] = [
        "rexomp",
        "_agy",
        "--role",
        "ask",
        "--prompt",
        "/prompt.md",
        "--package",
        "/pkg",
    ];

    #[test]
    fn a_new_session_passes_its_model_effort_and_first_message() {
        assert_eq!(argv(None, None, Start::New { message: None }), HEAD);
        assert_eq!(
            argv(
                Some("gemini-x"),
                Some("low"),
                Start::New {
                    message: Some("- why?")
                }
            ),
            [
                &HEAD[..],
                &[
                    "--model",
                    "gemini-x",
                    "--effort",
                    "low",
                    "--message",
                    "- why?"
                ]
            ]
            .concat()
        );
    }

    #[test]
    fn a_resume_passes_the_id_of_the_transcript_directory() {
        let resume = |session_file: &str| {
            argv(
                None,
                None,
                Start::Resume {
                    session_file,
                    message: Some("note"),
                },
            )
        };
        let logs = format!("/h/brain/{ID}/.system_generated/logs");
        ["transcript.jsonl", "transcript_full.jsonl"]
            .into_iter()
            .for_each(|file| {
                assert_eq!(
                    resume(&format!("{logs}/{file}")),
                    [&HEAD[..], &["--resume", ID, "--message", "note"]].concat()
                );
            });
        assert_eq!(
            resume("/other/s.jsonl"),
            [
                &HEAD[..],
                &["--resume", "/other/s.jsonl", "--message", "note"]
            ]
            .concat()
        );
    }

    #[test]
    fn a_conversation_id_is_a_directory_and_never_the_file() {
        assert_eq!(
            Agy::conversation_id(&format!("/w/{}/{ID}/t.jsonl", ID.replace('9', "8"))),
            Some(ID)
        );
        assert_eq!(Agy::conversation_id(&format!("/w/{ID}.jsonl")), None);
        assert_eq!(Agy::conversation_id(&format!("/w/{ID}")), None);
        assert_eq!(Agy::conversation_id(""), None);
    }
}
