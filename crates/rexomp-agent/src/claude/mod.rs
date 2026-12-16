pub mod package;

use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::prompt::{AgentWords, Role};
use crate::{Agent, AgentKind, Launch, ModelArgs, ModelSettings, Start, TranscriptEntry};
use package::ClaudePackage;

pub struct Claude;

impl Agent for Claude {
    fn kind(&self) -> AgentKind {
        AgentKind::Claude
    }

    fn installed(&self) -> bool {
        rexomp_exec::find_on_path("claude").is_some()
    }

    fn package(&self, data: &Path) -> io::Result<PathBuf> {
        ClaudePackage::ensure(&data.join("rexomp").join("claude"))
    }

    fn argv(&self, launch: &Launch<'_>) -> Vec<String> {
        let bypass = matches!(
            launch.role,
            Role::Ask | Role::Setup | Role::Dashboard | Role::Trigger
        )
        .then(|| {
            [
                "--permission-mode".to_owned(),
                "bypassPermissions".to_owned(),
            ]
        });
        let (resume, message) = match launch.start {
            Start::New { message } => (None, message),
            Start::Resume {
                session_file,
                message,
            } => (
                Path::new(session_file)
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned()),
                message,
            ),
        };
        [
            "claude".to_owned(),
            "--plugin-dir".to_owned(),
            launch.package.display().to_string(),
            "--append-system-prompt-file".to_owned(),
            launch.prompt.display().to_string(),
        ]
        .into_iter()
        .chain(
            launch
                .model
                .into_iter()
                .flat_map(|model| ["--model".to_owned(), model.to_owned()]),
        )
        .chain(
            launch
                .effort
                .into_iter()
                .flat_map(|effort| ["--effort".to_owned(), effort.to_owned()]),
        )
        .chain(bypass.into_iter().flatten())
        .chain(
            resume
                .into_iter()
                .flat_map(|uuid| ["--resume".to_owned(), uuid]),
        )
        .chain(message.map(str::to_owned))
        .collect()
    }

    fn model(&self, settings: &ModelSettings<'_>) -> ModelArgs {
        ModelArgs {
            model: settings
                .requested
                .or(settings.claude_model)
                .map(str::to_owned),
            effort: settings.claude_effort.map(str::to_owned),
        }
    }

    fn prompt(&self, role: Role) -> &'static str {
        role.template()
    }

    fn words(&self, package: &Path) -> AgentWords {
        AgentWords {
            session: "a Claude Code session",
            ask_with: "in the `AskUserQuestion` tool",
            ask_forms: "`AskUserQuestion` forms",
            wrap_doc: Cow::Owned(package.join("skills/rx-cli/wrap.md").display().to_string()),
            peer_messaging: "",
            models_help: " Claude Code's models for rexomp live in rexomp's config, never in Claude Code's own settings (`~/.claude` is refused): `agents.claude.models.<role>` takes a model alias or id and `agents.claude.effort.<role>` one of low, medium, high, xhigh, max, for the roles master, rexomp_tab, ask, setup, dashboard and trigger; unset, Claude Code's default applies. Ask before touching anything outside rexomp's config dir.",
            commands: Cow::Borrowed(""),
        }
    }

    fn transcript_entries(&self, line: &Value) -> Vec<TranscriptEntry> {
        let message = &line["message"];
        if line["type"] != "assistant" || message["role"] != "assistant" {
            return Vec::new();
        }
        let model = message["model"]
            .as_str()
            .filter(|model| *model != "<synthetic>")
            .map(|model| TranscriptEntry::Model(model.to_owned()));
        let usage = &message["usage"];
        let usage = usage.is_object().then(|| TranscriptEntry::Usage {
            tokens: [
                "input_tokens",
                "output_tokens",
                "cache_creation_input_tokens",
                "cache_read_input_tokens",
            ]
            .into_iter()
            .filter_map(|key| usage[key].as_u64())
            .sum(),
            cost: 0.0,
            message: message["id"].as_str().map(str::to_owned),
        });
        [model, usage].into_iter().flatten().collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::Claude;
    use crate::prompt::Role;
    use crate::{Agent, Launch, Start, TranscriptEntry};

    fn argv(role: Role, start: Start<'_>) -> Vec<String> {
        Claude.argv(&Launch {
            role,
            package: Path::new("/pkg"),
            prompt: Path::new("/prompt.md"),
            model: Some("opus"),
            effort: Some("high"),
            start,
            command: &[],
        })
    }

    const HEAD: [&str; 9] = [
        "claude",
        "--plugin-dir",
        "/pkg",
        "--append-system-prompt-file",
        "/prompt.md",
        "--model",
        "opus",
        "--effort",
        "high",
    ];

    #[test]
    fn a_new_session_sends_its_first_message_last() {
        assert_eq!(
            argv(
                Role::RexompTab,
                Start::New {
                    message: Some("brief")
                }
            ),
            [&HEAD[..], &["brief"]].concat()
        );
        assert_eq!(argv(Role::Master, Start::New { message: None }), HEAD);
    }

    #[test]
    fn a_resume_passes_the_transcript_stem_as_the_session_id() {
        let session_file = "/h/.claude/projects/-r/258a01b9-181c-4603-af79-a59fdc822666.jsonl";
        assert_eq!(
            argv(
                Role::RexompTab,
                Start::Resume {
                    session_file,
                    message: None
                }
            ),
            [
                &HEAD[..],
                &["--resume", "258a01b9-181c-4603-af79-a59fdc822666"]
            ]
            .concat()
        );
        assert_eq!(
            argv(
                Role::RexompTab,
                Start::Resume {
                    session_file,
                    message: Some("note")
                }
            ),
            [
                &HEAD[..],
                &["--resume", "258a01b9-181c-4603-af79-a59fdc822666", "note"]
            ]
            .concat()
        );
    }

    #[test]
    fn unattended_roles_bypass_permissions() {
        [Role::Ask, Role::Setup, Role::Dashboard, Role::Trigger]
            .into_iter()
            .for_each(|role| {
                assert_eq!(
                    argv(
                        role,
                        Start::New {
                            message: Some("go")
                        }
                    ),
                    [&HEAD[..], &["--permission-mode", "bypassPermissions", "go"]].concat()
                );
            });
    }

    #[test]
    fn reads_the_model_and_usage_of_assistant_lines_but_not_synthetic_ones() {
        let line = json!({
            "type": "assistant",
            "message": {
                "id": "msg_1",
                "role": "assistant",
                "model": "claude-haiku-5-5",
                "usage": {
                    "input_tokens": 2,
                    "output_tokens": 9,
                    "cache_creation_input_tokens": 302,
                    "cache_read_input_tokens": 45078,
                    "output_tokens_details": {"thinking_tokens": 0}
                }
            }
        });
        assert_eq!(
            Claude.transcript_entries(&line),
            [
                TranscriptEntry::Model("claude-haiku-5-5".to_owned()),
                TranscriptEntry::Usage {
                    tokens: 45391,
                    cost: 0.0,
                    message: Some("msg_1".to_owned())
                }
            ]
        );
        let synthetic = json!({
            "type": "assistant",
            "message": {"role": "assistant", "model": "<synthetic>"}
        });
        assert!(Claude.transcript_entries(&synthetic).is_empty());
    }
}
