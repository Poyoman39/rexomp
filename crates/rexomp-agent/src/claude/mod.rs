pub mod package;

use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::prompt::{AgentWords, Role};
use crate::{Agent, AgentKind, Launch, ModelArgs, ModelSettings, Start, TranscriptEntry};
use package::ClaudePackage;

pub const IMAGE_EXTENSIONS: [&str; 3] = [".png", ".jpg", ".jpeg"];

pub struct Claude;

impl Claude {
    /// The image files a reply names, without the Markdown or quotes around them.
    pub fn image_paths(text: &str) -> impl Iterator<Item = &str> {
        text.split(|c: char| c.is_whitespace() || matches!(c, '`' | '"'))
            .map(|word| word.rsplit_once("](").map_or(word, |(_, target)| target))
            .map(|word| {
                word.trim_start_matches(|c: char| !c.is_alphanumeric() && !"/.~_".contains(c))
                    .trim_end_matches(|c: char| !c.is_alphanumeric())
            })
            .filter(|path| {
                !path.contains(['*', '<', '>'])
                    && Path::new(path).extension().is_some_and(|extension| {
                        IMAGE_EXTENSIONS
                            .iter()
                            .any(|image| extension.eq_ignore_ascii_case(&image[1..]))
                    })
            })
    }
}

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
        // With `=`: the option takes every word after it otherwise, the first message included.
        let no_nesting =
            (launch.role == Role::Sub).then(|| "--disallowedTools=Agent,Task".to_owned());
        let bypass = launch.unattended.then(|| {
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
        .chain(no_nesting)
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
        settings.chosen()
    }

    fn prompt(&self, role: Role) -> &'static str {
        role.template()
    }

    fn words(&self, _role: Role, package: &Path) -> AgentWords {
        AgentWords {
            session: "a Claude Code session",
            ask_with: "in the `AskUserQuestion` tool",
            ask_forms: "`AskUserQuestion` forms",
            wrap_doc: Cow::Owned(package.join("skills/rx-cli/wrap.md").display().to_string()),
            peer_messaging: "",
            models_help: " Claude Code's models for rexomp live in rexomp's config, never in Claude Code's own settings (`~/.claude` is refused): `agents.claude.models.<role>` takes a model alias or id and `agents.claude.effort.<role>` one of low, medium, high, xhigh, max, for the roles master, rexomp_tab, child_tab (a rexompTab spawned by another one; unset, as rexomp_tab), ask, setup, dashboard and trigger; unset, Claude Code's default applies. Ask before touching anything outside rexomp's config dir.",
            notes: Cow::Borrowed(""),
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
        // Claude has no report call: its last reply naming images stands for one.
        let report = message["content"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .filter(|block| block["type"] == "text")
            .filter_map(|block| block["text"].as_str())
            .find(|text| Self::image_paths(text).next().is_some())
            .map(|text| TranscriptEntry::Report(text.to_owned()));
        [model, usage, report].into_iter().flatten().collect()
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
            unattended: matches!(
                role,
                Role::Ask | Role::Setup | Role::Dashboard | Role::Trigger
            ),
            native_subagents: role != Role::Sub,
            start,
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
    fn a_sub_has_no_subagent_tool_and_keeps_its_first_message() {
        let start = Start::New {
            message: Some("task"),
        };
        assert_eq!(
            argv(Role::Sub, start),
            [&HEAD[..], &["--disallowedTools=Agent,Task", "task"]].concat()
        );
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

    #[test]
    fn only_a_text_block_naming_an_image_is_a_report() {
        let entries = |content: serde_json::Value| {
            Claude.transcript_entries(
                &json!({"type": "assistant", "message": {"role": "assistant", "content": content}}),
            )
        };
        assert_eq!(
            entries(json!([{"type": "text", "text": "See `/tmp/a.png`."}])),
            [TranscriptEntry::Report("See `/tmp/a.png`.".to_owned())]
        );
        assert!(entries(json!([{"type": "text", "text": "Converts .png files"}])).is_empty());
        assert!(
            entries(json!([
                {"type": "thinking", "thinking": "/tmp/a.png"},
                {"type": "tool_use", "name": "Read", "input": {"file_path": "/tmp/a.png"}}
            ]))
            .is_empty()
        );
    }

    #[test]
    fn image_paths_come_out_of_their_markdown_and_quotes() {
        let images = |text| Claude::image_paths(text).collect::<Vec<_>>();
        [
            "/tmp/a.png",
            "`/tmp/a.png`,",
            "\"/tmp/a.png\"",
            "'/tmp/a.png'",
            "(/tmp/a.png).",
            "**/tmp/a.png**",
            "![the new page](/tmp/a.png)",
            "[a.png](/tmp/a.png \"title\")",
            "[`a.png`](/tmp/a.png)",
        ]
        .into_iter()
        .for_each(|text| assert_eq!(images(text).last(), Some(&"/tmp/a.png"), "{text}"));
        assert_eq!(
            images("./a.JPG ~/b.jpeg ../c.png app/(group)/[id]/d.png"),
            ["./a.JPG", "~/b.jpeg", "../c.png", "app/(group)/[id]/d.png"]
        );
        assert!(images("`.png` and *.jpg, shots/*.png, a.png.txt").is_empty());
    }
}
