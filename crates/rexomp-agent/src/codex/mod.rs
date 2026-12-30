pub mod transcript;

use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::claude::package::ClaudePackage;
use crate::native::{NativeAgent, Natives};
use crate::prompt::{AgentWords, Role};
use crate::{Agent, AgentKind, Launch, ModelArgs, ModelSettings, Start, TranscriptEntry};

const APP_BINARY: &str = "/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex";
const UUID_LEN: usize = 36;

/// The settings of `[agents]`, beside the types it names.
const RESERVED: [&str; 8] = [
    "enabled",
    "max_concurrent_threads_per_session",
    "max_threads",
    "max_depth",
    "job_max_runtime_seconds",
    "default_subagent_model",
    "default_subagent_reasoning_effort",
    "interrupt_message",
];

pub struct Codex;

impl Codex {
    /// A TOML basic string. Not JSON: Codex takes a value its TOML parser refuses (an escaped
    /// surrogate pair, a raw DEL) as literal text, without an error.
    pub fn quoted(text: &str) -> String {
        let mut quoted = String::with_capacity(text.len() + 2);
        quoted.push('"');
        for c in text.chars() {
            match c {
                '"' => quoted.push_str("\\\""),
                '\\' => quoted.push_str("\\\\"),
                '\n' => quoted.push_str("\\n"),
                '\t' => quoted.push_str("\\t"),
                c if c.is_ascii_control() => quoted.push_str(&format!("\\u{:04X}", u32::from(c))),
                c => quoted.push(c),
            }
        }
        quoted.push('"');
        quoted
    }

    fn agent_file(agent: &NativeAgent) -> String {
        [
            ("model", agent.model.as_deref()),
            ("model_reasoning_effort", agent.effort.as_deref()),
            ("developer_instructions", Some(agent.prompt.as_str())),
        ]
        .into_iter()
        .filter_map(|(key, value)| Some(format!("{key} = {}\n", Self::quoted(value?))))
        .collect()
    }

    /// The settings that name each type and its file in `dir`.
    fn agent_settings(natives: &Natives) -> impl Iterator<Item = String> {
        natives.agents.iter().map(|agent| {
            let file = natives.dir.join(format!("{}.toml", agent.name));
            format!(
                "agents.{}={{description={},config_file={}}}",
                agent.name,
                Self::quoted(&agent.description),
                Self::quoted(&file.to_string_lossy())
            )
        })
    }

    /// `codex` on PATH, else the one the ChatGPT app ships.
    pub fn binary() -> Option<PathBuf> {
        rexomp_exec::find_on_path("codex")
            .or_else(|| Some(PathBuf::from(APP_BINARY)).filter(|path| path.is_file()))
    }

    /// The session id in a rollout's name, `rollout-<time>-<uuid>.jsonl`. Going back in a session
    /// moves it to `rollout-<time>-<uuid>_<revision>.jsonl`.
    pub fn session_id(rollout: &str) -> Option<&str> {
        let stem = Path::new(rollout).file_stem()?.to_str()?;
        let stem = stem.split_once('_').map_or(stem, |(session, _)| session);
        stem.get(stem.len().checked_sub(UUID_LEN)?..)
    }
}

impl Agent for Codex {
    fn kind(&self) -> AgentKind {
        AgentKind::Codex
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
            // A file with another name is passed whole, for Codex to refuse it by name.
            Start::Resume {
                session_file,
                message,
            } => (
                Some(Self::session_id(session_file).unwrap_or(session_file)),
                message,
            ),
        };
        let settings = launch.natives.into_iter().flat_map(Self::agent_settings);
        launch
            .runner("_codex", resume, message)
            .into_iter()
            .chain(settings.flat_map(|setting| ["--config".to_owned(), setting]))
            .collect()
    }

    fn model(&self, settings: &ModelSettings<'_>) -> ModelArgs {
        settings.chosen()
    }

    fn prompt(&self, role: Role) -> &'static str {
        role.template()
    }

    fn words(&self, role: Role, package: &Path) -> AgentWords {
        AgentWords {
            session: "a Codex session",
            ask_with: "in chat",
            ask_forms: "questions",
            wrap_doc: Cow::Owned(package.join("skills/rx-cli/wrap.md").display().to_string()),
            peer_messaging: "",
            models_help: " Codex's settings for rexomp live in rexomp's config, never in Codex's own (`~/.codex` is refused): `agents.codex.models.<role>` takes a model id and `agents.codex.effort.<role>` one of none, minimal, low, medium, high, xhigh, max, ultra (each model accepts only some of them), for the roles master, rexomp_tab, child_tab (a rexompTab spawned by another one; unset, as rexomp_tab), ask, setup, dashboard and trigger; unset, Codex's default applies. `agents.codex.sandbox` is `workspace-write` (the default) or `danger-full-access`. Ask before touching anything outside rexomp's config dir.",
            native_call: "your `spawn_agent` tool and the subagent's name as `agent_type`",
            notes: if role == Role::Sub {
                Cow::Borrowed(
                    "- To push, when your task asks for it, use `git push origin HEAD`, without `-u`: the sandbox keeps `.git/config` read-only.",
                )
            } else {
                Cow::Owned(format!(
                    concat!(
                        "- Wherever these instructions or {{{{user_name}}}} name `/rx-<name> [arguments]`, it is `rx-<name> [arguments]` here, without the slash: {{{{user_name}}}} types it as a message (`$rx-<name>` works too). To run one yourself, read `{0}/rx-commands/rx-<name>.md` and follow it, with the arguments in place of `$ARGUMENTS`.\n",
                        "- The `rx-cli` and `rx-config` skills are `{0}/skills/<skill>/SKILL.md`.\n",
                        "- Your todo list is the `update_plan` tool (`tools.update_plan` in the `exec` tool): for a request with two parts or more, call it before anything else with every step, then again each time a step starts or is done. {{{{user_name}}}} follows your progress only there.\n",
                        "- Run every long-lived command (server, watcher) with `{{{{bin}}}} term --label <name> -- '<command line>'`, the whole command line as one quoted argument (put a multi-line script in a file first): it runs in a pane beside you.\n",
                        "- When you push, use `git push origin HEAD`, without `-u`: the sandbox keeps `.git/config` read-only, and the main checkout too when you have a worktree. Where these instructions say to merge into `main` from the main checkout, rebase on `origin/main` and run `git push origin HEAD:main` instead.",
                    ),
                    package.display()
                ))
            },
        }
    }

    fn takes(&self, agent: &NativeAgent, _cwd: &Path) -> bool {
        !RESERVED.contains(&agent.name.as_str()) && self.kind().has_effort(agent.effort.as_deref())
    }

    fn native_files(&self, agents: &[NativeAgent]) -> Vec<(String, String)> {
        agents
            .iter()
            .map(|agent| (format!("{}.toml", agent.name), Self::agent_file(agent)))
            .collect()
    }

    fn transcript_entries(&self, line: &Value) -> Vec<TranscriptEntry> {
        transcript::entries(line)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Codex;
    use crate::native::testing::{HARD, agent};
    use crate::native::{NativeAgent, Natives};
    use crate::prompt::Role;
    use crate::{Agent, Launch, Start};

    const UUID: &str = "019b6a3e-7c41-7d02-9f55-2f1f0a6c8e11";

    fn argv<'a>(model: Option<&'a str>, effort: Option<&'a str>, start: Start<'a>) -> Vec<String> {
        Codex.argv(&Launch {
            role: Role::RexompTab,
            package: Path::new("/pkg"),
            prompt: Path::new("/prompt.md"),
            model,
            effort,
            unattended: false,
            native_subagents: true,
            natives: None,
            start,
        })
    }

    const HEAD: [&str; 8] = [
        "rexomp",
        "_codex",
        "--role",
        "rexomp_tab",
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
                Some("gpt-5.5"),
                Some("high"),
                Start::New {
                    message: Some("- brief")
                }
            ),
            [
                &HEAD[..],
                &[
                    "--model",
                    "gpt-5.5",
                    "--effort",
                    "high",
                    "--message",
                    "- brief"
                ]
            ]
            .concat()
        );
    }

    #[test]
    fn a_resume_passes_the_uuid_of_its_rollout() {
        let rollout =
            format!("/h/.codex/sessions/2026/12/28/rollout-2026-12-28T17-31-02-{UUID}.jsonl");
        assert_eq!(
            argv(
                None,
                None,
                Start::Resume {
                    session_file: &rollout,
                    message: Some("note")
                }
            ),
            [&HEAD[..], &["--resume", UUID, "--message", "note"]].concat()
        );
        let rewound = rollout.replace(".jsonl", "_01a2c624-398b-7850-a2fc-becb072756ca.jsonl");
        assert_eq!(Codex::session_id(&rewound), Some(UUID));
        assert_eq!(Codex::session_id("/s.jsonl"), None);
    }

    #[test]
    fn each_type_is_a_setting_that_names_its_file() {
        let natives = Natives {
            agents: vec![agent("coder")],
            dir: "/n".into(),
        };
        let argv = Codex.argv(&Launch {
            role: Role::RexompTab,
            package: Path::new("/pkg"),
            prompt: Path::new("/prompt.md"),
            model: None,
            effort: None,
            unattended: false,
            native_subagents: true,
            natives: Some(&natives),
            start: Start::New { message: None },
        });
        let setting = format!(
            "agents.coder={{description={},config_file=\"/n/coder.toml\"}}",
            Codex::quoted(HARD)
        );
        assert_eq!(argv, [&HEAD[..], &["--config", &setting]].concat());
        assert_eq!(
            Codex.native_files(&natives.agents),
            [(
                "coder.toml".to_owned(),
                format!(
                    "model = \"m/x\"\nmodel_reasoning_effort = \"high\"\ndeveloper_instructions = {}\n",
                    Codex::quoted(HARD)
                )
            )]
        );
    }

    #[test]
    fn a_name_or_an_effort_codex_does_not_take_stays_a_sub() {
        let cwd = Path::new("/");
        assert!(Codex.takes(&agent("coder"), cwd));
        assert!(!Codex.takes(&agent("enabled"), cwd));
        let auto = NativeAgent {
            effort: Some("auto".to_owned()),
            ..agent("coder")
        };
        assert!(!Codex.takes(&auto, cwd));
    }
}
