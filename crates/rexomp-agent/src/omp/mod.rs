pub mod package;
pub mod roles;

use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::native::NativeAgent;
use crate::prompt::{AgentWords, Role};
use crate::{Agent, AgentKind, Launch, ModelArgs, ModelSettings, Start, TranscriptEntry};
use package::LaunchPackage;
use roles::ModelRoles;

/// The settings that go with the subagent types, beside their files.
const NATIVE_SETTINGS: &str = "settings.yml";
/// Every built-in tool a read-only subagent gets: none writes a file but the shell.
const READ_ONLY_TOOLS: [&str; 6] = ["read", "grep", "glob", "find", "bash", "web_search"];

pub struct Omp;

impl Omp {
    /// Agent files of the user or the project win over an extension's.
    fn is_defined_elsewhere(name: &str, cwd: &Path) -> bool {
        cwd.ancestors()
            .map(|dir| dir.join(".omp"))
            .chain([roles::agent_dir()])
            .filter_map(|dir| std::fs::read_dir(dir.join("agents")).ok())
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
            .filter_map(|path| std::fs::read_to_string(path).ok())
            .any(|text| Self::file_name(&text) == Some(name))
    }

    /// The `name` in the frontmatter of an agent file.
    fn file_name(text: &str) -> Option<&str> {
        let mut lines = text.lines();
        lines.next().filter(|line| line.trim_end() == "---")?;
        lines
            .take_while(|line| line.trim_end() != "---")
            .find_map(|line| line.strip_prefix("name:"))
            .map(|name| name.trim().trim_matches(['"', '\'']))
    }

    /// The model with `effort` as its level: that of the setting, or of the role it names, would win
    /// otherwise.
    fn leveled_model(agent: &NativeAgent) -> Option<String> {
        let model = agent.model.as_deref()?;
        let Some(effort) = &agent.effort else {
            return Some(model.to_owned());
        };
        let bare = match model.rsplit_once(':') {
            Some((bare, level)) if AgentKind::Omp.efforts().contains(&level) => bare,
            _ => model,
        };
        Some(format!("{bare}:{effort}"))
    }

    /// JSON strings are YAML ones.
    fn agent_file(agent: &NativeAgent) -> String {
        let field = |key: &str, value: Value| format!("{key}: {value}\n");
        [
            Some(field("name", json!(agent.name))),
            Some(field("description", json!(agent.description))),
            Self::leveled_model(agent).map(|model| field("model", json!(model))),
            agent
                .effort
                .as_ref()
                .map(|effort| field("thinkingLevel", json!(effort))),
            (!agent.write).then(|| field("tools", json!(READ_ONLY_TOOLS))),
            Some(field("spawns", json!([]))),
        ]
        .into_iter()
        .flatten()
        .fold("---\n".to_owned(), |file, field| file + &field)
            + "---\n"
            + &agent.prompt
            + "\n"
    }

    /// The user's own settings for these names would win over the files; the cap at the caller's
    /// effort would lower theirs.
    fn native_settings(agents: &[NativeAgent]) -> String {
        let models: Map<String, Value> = agents
            .iter()
            .filter_map(|agent| Some((agent.name.clone(), json!(Self::leveled_model(agent)?))))
            .collect();
        let off: Map<String, Value> = agents
            .iter()
            .map(|agent| (agent.name.clone(), json!("off")))
            .collect();
        let mut task = json!({
            "agentModelOverrides": models,
            "agentPrewalk": off,
        });
        let has_level = |agent: &NativeAgent| {
            agent.effort.is_some()
                || agent
                    .model
                    .as_ref()
                    .is_some_and(|model| model.starts_with('@') || model.contains(':'))
        };
        if agents.iter().any(has_level) {
            task["capEffortAtParent"] = json!(false);
        }
        json!({ "task": task }).to_string()
    }
}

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
        let natives = launch.natives.map(|natives| natives.dir.as_path());
        let configs = configs.chain(natives.into_iter().flat_map(|dir| {
            [
                "--config".to_owned(),
                dir.join(NATIVE_SETTINGS).display().to_string(),
            ]
        }));
        let extensions = std::iter::once(launch.package)
            .chain(natives)
            .flat_map(|dir| ["-e".to_owned(), dir.display().to_string()]);
        let (resume, message) = match launch.start {
            Start::New { message } => (None, message),
            Start::Resume {
                session_file,
                message,
            } => (Some(session_file), message),
        };
        std::iter::once("omp".to_owned())
            .chain(extensions)
            .chain([
                "--append-system-prompt".to_owned(),
                launch.prompt.display().to_string(),
            ])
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
            native_call: "your `task` tool and the subagent's name as `agent`",
            notes: Cow::Borrowed(""),
        }
    }

    fn takes(&self, agent: &NativeAgent, cwd: &Path) -> bool {
        // omp keeps these two names for itself.
        !matches!(agent.name.as_str(), "main" | "sub")
            && self.kind().has_effort(agent.effort.as_deref())
            && !Self::is_defined_elsewhere(&agent.name, cwd)
    }

    fn native_files(&self, agents: &[NativeAgent]) -> Vec<(String, String)> {
        let package = json!({"name": "rexomp-subagents", "private": true, "omp": {}});
        agents
            .iter()
            .map(|agent| (format!("agents/{}.md", agent.name), Self::agent_file(agent)))
            .chain([
                ("package.json".to_owned(), package.to_string()),
                (NATIVE_SETTINGS.to_owned(), Self::native_settings(agents)),
            ])
            .collect()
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
        let effort = (line["type"] == "thinking_level_change")
            .then(|| line["thinkingLevel"].as_str())
            .flatten()
            .map(|effort| TranscriptEntry::Effort(effort.to_owned()));
        [model, effort, todo, usage, report]
            .into_iter()
            .flatten()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::{Value, json};

    use super::Omp;
    use crate::native::testing::{HARD, agent};
    use crate::native::{NativeAgent, Natives};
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
                natives: None,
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

    /// The frontmatter by key, each value read as JSON, and the body.
    fn read(file: &str) -> (Value, &str) {
        let (head, body) = file
            .strip_prefix("---\n")
            .and_then(|file| file.split_once("\n---\n"))
            .unwrap();
        let fields = head.lines().map(|line| {
            let (key, value) = line.split_once(": ").unwrap();
            (key.to_owned(), serde_json::from_str(value).unwrap())
        });
        (Value::Object(fields.collect()), body)
    }

    #[test]
    fn an_agent_file_keeps_every_field_and_a_read_only_one_gets_no_file_tool() {
        let reader = NativeAgent {
            write: false,
            model: None,
            effort: None,
            ..agent("reader")
        };
        let files = Omp.native_files(&[agent("coder"), reader]);
        let paths: Vec<&str> = files.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "agents/coder.md",
                "agents/reader.md",
                "package.json",
                "settings.yml"
            ]
        );
        let (coder, body) = read(&files[0].1);
        assert_eq!(
            coder,
            json!({"name": "coder", "description": HARD, "model": "m/x:high", "thinkingLevel": "high", "spawns": []})
        );
        assert_eq!(body, format!("{HARD}\n"));
        let (reader, _) = read(&files[1].1);
        assert_eq!(
            reader,
            json!({
                "name": "reader", "description": HARD, "spawns": [],
                "tools": ["read", "grep", "glob", "find", "bash", "web_search"],
            })
        );
        let settings: Value = serde_json::from_str(&files[3].1).unwrap();
        assert_eq!(
            settings,
            json!({"task": {
                "agentModelOverrides": {"coder": "m/x:high"},
                "agentPrewalk": {"coder": "off", "reader": "off"},
                "capEffortAtParent": false,
            }})
        );
    }

    #[test]
    fn a_level_in_the_model_gives_way_to_the_effort_and_alone_still_lifts_the_cap() {
        let settings = |model: &str, effort: Option<&str>| {
            let agent = NativeAgent {
                model: Some(model.to_owned()),
                effort: effort.map(str::to_owned),
                ..agent("a")
            };
            let settings: Value = serde_json::from_str(&Omp::native_settings(&[agent])).unwrap();
            let task = &settings["task"];
            (
                task["agentModelOverrides"]["a"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
                task["capEffortAtParent"] == false,
            )
        };
        assert_eq!(
            settings("m/x:low", Some("high")),
            ("m/x:high".to_owned(), true)
        );
        assert_eq!(settings("m/x:low", None), ("m/x:low".to_owned(), true));
        assert_eq!(
            settings("m/x:8b", Some("high")),
            ("m/x:8b:high".to_owned(), true)
        );
        assert_eq!(
            settings("@smol", Some("low")),
            ("@smol:low".to_owned(), true)
        );
        assert_eq!(settings("@smol", None), ("@smol".to_owned(), true));
        assert_eq!(settings("m/x", None), ("m/x".to_owned(), false));
    }

    #[test]
    fn a_definition_omp_would_not_run_as_it_is_stays_a_sub() {
        let tmp = tempfile::tempdir().unwrap();
        let own = tmp.path().join(".omp/agents");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("x.md"), "---\nname: \"mine\"\n---\nname: body\n").unwrap();
        let cwd = tmp.path().join("repo");
        let takes = |name: &str, effort: &str| {
            let agent = NativeAgent {
                effort: Some(effort.to_owned()),
                ..agent(name)
            };
            Omp.takes(&agent, &cwd)
        };
        assert!(takes("body", "high"));
        assert!(!takes("mine", "high"), "the user's own file wins in omp");
        assert!(!takes("sub", "high") && !takes("main", "high"));
        assert!(!takes("body", "ultra"));
    }

    #[test]
    fn the_types_are_loaded_from_their_own_folder() {
        let natives = Natives {
            agents: vec![agent("coder")],
            dir: "/n".into(),
        };
        let argv = Omp.argv(&Launch {
            role: Role::Master,
            package: Path::new("/pkg"),
            prompt: Path::new("/p.md"),
            model: None,
            effort: None,
            unattended: false,
            native_subagents: true,
            natives: Some(&natives),
            start: Start::New { message: None },
        });
        let prompt = "--append-system-prompt";
        assert_eq!(
            argv,
            [
                "omp",
                "-e",
                "/pkg",
                "-e",
                "/n",
                prompt,
                "/p.md",
                "--config",
                "/n/settings.yml"
            ]
        );
    }
}
