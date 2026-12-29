pub mod package;
pub mod roles;

use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::prompt::{AgentWords, Role};
use crate::{Agent, AgentKind, Launch, ModelArgs, ModelSettings, Start, TranscriptEntry};
use package::LaunchPackage;
use roles::ModelRoles;

pub struct Omp;

impl Agent for Omp {
    fn kind(&self) -> AgentKind {
        AgentKind::Omp
    }

    fn installed(&self) -> bool {
        rexomp_exec::find_on_path("omp").is_some()
    }

    fn package(&self, data: &Path) -> io::Result<PathBuf> {
        LaunchPackage::ensure(&data.join("rexomp").join("omp"))
    }

    fn argv(&self, launch: &Launch<'_>) -> Vec<String> {
        let configs = [
            (launch.unattended, "ask.yml"),
            (launch.role == Role::Sub, "sub.yml"),
            (
                launch.role != Role::Sub && !launch.native_subagents,
                "only.yml",
            ),
        ]
        .into_iter()
        .filter(|(applies, _)| *applies)
        .flat_map(|(_, file)| {
            [
                "--config".to_owned(),
                launch.package.join(file).display().to_string(),
            ]
        });
        let (resume, message) = match launch.start {
            Start::New { message } => (None, message),
            Start::Resume {
                session_file,
                message,
            } => (Some(session_file), message),
        };
        [
            "omp".to_owned(),
            "-e".to_owned(),
            launch.package.display().to_string(),
            "--append-system-prompt".to_owned(),
            launch.prompt.display().to_string(),
        ]
        .into_iter()
        .chain(configs)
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
                .flat_map(|effort| ["--thinking".to_owned(), effort.to_owned()]),
        )
        .chain(
            resume
                .into_iter()
                .flat_map(|file| ["--resume".to_owned(), file.to_owned()]),
        )
        .chain(
            message
                .into_iter()
                .flat_map(|text| ["--".to_owned(), text.to_owned()]),
        )
        .collect()
    }

    fn model(&self, settings: &ModelSettings<'_>) -> ModelArgs {
        ModelArgs {
            model: ModelRoles::model(
                settings.runner,
                settings.deadline,
                settings.requested.unwrap_or(settings.omp),
                settings.cache,
            ),
            effort: settings.configured.effort.clone(),
        }
    }

    fn prompt(&self, role: Role) -> &'static str {
        role.template()
    }

    fn words(&self, _role: Role, _package: &Path) -> AgentWords {
        AgentWords {
            session: "an omp session",
            ask_with: "in the `ask` tool",
            ask_forms: "`ask` forms",
            wrap_doc: Cow::Borrowed("skill://rx-cli/wrap.md"),
            peer_messaging: " Never reach the master through omp peer messaging (`agent://<pid>`).",
            models_help: "",
            notes: Cow::Borrowed(""),
        }
    }

    fn transcript_entries(&self, line: &Value) -> Vec<TranscriptEntry> {
        let message = &line["message"];
        let model = if message["role"] == "assistant"
            && let Some(model) = message["model"].as_str()
        {
            Some(TranscriptEntry::Model(model.to_owned()))
        } else if line["type"] == "model_change"
            && let Some(model) = line["model"].as_str()
        {
            Some(TranscriptEntry::ModelChange(model.to_owned()))
        } else {
            None
        };
        let todo = (message["role"] == "toolResult"
            && message["toolName"] == "todo"
            && !message["details"].is_null())
        .then(|| TranscriptEntry::Todo(message["details"].clone()));
        let usage = if line["usage"].is_object() {
            &line["usage"]
        } else {
            &message["usage"]
        };
        let usage = usage.is_object().then(|| TranscriptEntry::Usage {
            tokens: usage["totalTokens"].as_u64().unwrap_or(0),
            cost: usage["cost"]["total"].as_f64().unwrap_or(0.0),
            message: None,
        });
        let report = (message["role"] == "assistant")
            .then(|| {
                message["content"].as_array().and_then(|content| {
                    content.iter().rev().find_map(|c| {
                        let to_agent = c["arguments"]["path"]
                            .as_str()
                            .is_some_and(|p| p.starts_with("agent://"));
                        (c["type"] == "toolCall" && c["name"] == "write" && to_agent)
                            .then(|| c["arguments"]["content"].as_str().map(str::to_owned))
                            .flatten()
                    })
                })
            })
            .flatten()
            .map(TranscriptEntry::Report);
        [model, todo, usage, report].into_iter().flatten().collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::Omp;
    use crate::prompt::Role;
    use crate::{Agent, Launch, Start};

    #[test]
    fn each_overlay_is_loaded_only_where_it_applies() {
        let argv = |role, effort, unattended, native_subagents| {
            Omp.argv(&Launch {
                role,
                package: Path::new("/pkg"),
                prompt: Path::new("/p.md"),
                model: None,
                effort,
                unattended,
                native_subagents,
                start: Start::New { message: None },
            })
            .split_off(5)
        };
        assert!(argv(Role::Master, None, false, true).is_empty());
        assert_eq!(
            argv(Role::Ask, None, true, true),
            ["--config", "/pkg/ask.yml"]
        );
        assert_eq!(
            argv(Role::RexompTab, None, false, false),
            ["--config", "/pkg/only.yml"]
        );
        assert_eq!(
            argv(Role::Sub, Some("high"), false, false),
            ["--config", "/pkg/sub.yml", "--thinking", "high"]
        );
        assert_eq!(
            argv(Role::Sub, None, true, false),
            ["--config", "/pkg/ask.yml", "--config", "/pkg/sub.yml"]
        );
    }
}
