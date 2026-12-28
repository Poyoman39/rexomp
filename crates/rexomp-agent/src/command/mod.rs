use std::borrow::Cow;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::claude::package::ClaudePackage;
use crate::prompt::{AgentWords, Role};
use crate::{Agent, AgentKind, Launch, ModelArgs, ModelSettings, Start, TranscriptEntry};

pub struct Command;

impl Agent for Command {
    fn kind(&self) -> AgentKind {
        AgentKind::Command
    }

    fn installed(&self) -> bool {
        false
    }

    fn package(&self, data: &Path) -> io::Result<PathBuf> {
        ClaudePackage::ensure(&data.join("rexomp").join("claude"))
    }

    fn argv(&self, launch: &Launch<'_>) -> Vec<String> {
        let (Start::New { message } | Start::Resume { message, .. }) = launch.start;
        let prompt = fs::read_to_string(launch.prompt).unwrap_or_default();
        let first = [prompt.trim_end(), message.unwrap_or_default()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        ["rexomp", "_proxy", "--role", launch.role.name()]
            .into_iter()
            .map(str::to_owned)
            .chain(
                (!first.is_empty())
                    .then(|| ["--message".to_owned(), first])
                    .into_iter()
                    .flatten(),
            )
            .chain(std::iter::once("--".to_owned()))
            .chain(launch.command.iter().cloned())
            .collect()
    }

    fn model(&self, _settings: &ModelSettings<'_>) -> ModelArgs {
        ModelArgs::default()
    }

    fn prompt(&self, role: Role) -> &'static str {
        role.template()
    }

    fn words(&self, _role: Role, package: &Path) -> AgentWords {
        AgentWords {
            session: "an agent session",
            ask_with: "in chat",
            ask_forms: "questions",
            wrap_doc: Cow::Owned(package.join("skills/rx-cli/wrap.md").display().to_string()),
            peer_messaging: "",
            models_help: " The agent command rexomp runs, model flags included, is `agents.command.argv` in rexomp's config (an array of strings, for example `[\"gemini\", \"--model\", \"<model>\"]`); rexomp sets no model of its own for it. Ask before touching anything outside rexomp's config dir.",
            notes: Cow::Owned(format!(
                "This agent has no slash commands. Wherever these instructions or {{{{user_name}}}} name `/rx-<name> [arguments]`, read `{}/rx-<name>.md` and follow it, with the arguments in place of `$ARGUMENTS`.",
                package.join("rx-commands").display()
            )),
        }
    }

    fn transcript_entries(&self, _line: &Value) -> Vec<TranscriptEntry> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Command;
    use crate::prompt::Role;
    use crate::{Agent, Launch, Start};

    #[test]
    fn the_proxy_types_the_prompt_then_the_start_message_into_the_configured_command() {
        let tmp = tempfile::tempdir().unwrap();
        let prompt = tmp.path().join("rexomp_tab.md");
        std::fs::write(&prompt, "You are a rexompTab.\n").unwrap();
        let command = ["gemini".to_owned(), "--yolo".to_owned()];
        let argv = |start| {
            Command.argv(&Launch {
                role: Role::RexompTab,
                package: Path::new("/pkg"),
                prompt: &prompt,
                model: None,
                effort: None,
                start,
                command: &command,
            })
        };
        let head = ["rexomp", "_proxy", "--role", "rexomp_tab", "--message"];
        assert_eq!(
            argv(Start::New {
                message: Some("brief")
            }),
            [
                &head[..],
                &["You are a rexompTab.\n\nbrief", "--", "gemini", "--yolo"]
            ]
            .concat()
        );
        assert_eq!(
            argv(Start::Resume {
                session_file: "/s.jsonl",
                message: None
            }),
            [
                &head[..],
                &["You are a rexompTab.", "--", "gemini", "--yolo"]
            ]
            .concat()
        );
    }
}
