//! Agent adapters of rexomp (architecture §14).

pub mod agent;
pub mod agy;
pub mod answer;
pub mod claude;
pub mod codex;
pub mod native;
pub mod omp;
pub mod prompt;
pub mod subagents;

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rexomp_exec::Runner;
use serde_json::Value;

use agy::Agy;
use claude::Claude;
use codex::Codex;
use native::{NativeAgent, Natives};
use omp::Omp;
use omp::roles::RolesCache;
use prompt::{AgentWords, Role};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AgentKind {
    Omp,
    Claude,
    Codex,
    Agy,
}

impl AgentKind {
    const ALL: [AgentKind; 4] = [
        AgentKind::Omp,
        AgentKind::Claude,
        AgentKind::Codex,
        AgentKind::Agy,
    ];
    /// The names `--agent` and the `agent.*` keys take.
    pub const NAMES: [&str; 4] = [
        AgentKind::Omp.name(),
        AgentKind::Claude.name(),
        AgentKind::Codex.name(),
        AgentKind::Agy.name(),
    ];
    /// The kinds picked when `agent.kind` is unset, the first installed one first.
    const AUTOMATIC: [AgentKind; 2] = [AgentKind::Omp, AgentKind::Claude];

    pub const fn name(self) -> &'static str {
        match self {
            AgentKind::Omp => "omp",
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Agy => "agy",
        }
    }

    pub fn parse(name: &str) -> Result<AgentKind, String> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.name() == name)
            .ok_or_else(|| match name {
                "command" => "the `command` agent was removed in rexomp 1.60.0".to_owned(),
                _ => format!("unknown agent `{name}`"),
            })
    }

    /// The levels its `--effort` takes; each model may accept only some of them.
    pub fn efforts(self) -> &'static [&'static str] {
        match self {
            AgentKind::Omp => &[
                "off",
                "minimal",
                "low",
                "medium",
                "high",
                "xhigh",
                "max",
                "persistent",
                "auto",
            ],
            AgentKind::Claude => &["low", "medium", "high", "xhigh", "max"],
            AgentKind::Codex => &[
                "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
            ],
            AgentKind::Agy => &["none", "low", "medium", "high", "xhigh", "max"],
        }
    }

    /// Whether it has the effort a setting names, if any.
    pub fn has_effort(self, effort: Option<&str>) -> bool {
        effort.is_none_or(|effort| self.efforts().contains(&effort))
    }

    pub fn agent(self) -> &'static dyn Agent {
        match self {
            AgentKind::Omp => &Omp,
            AgentKind::Claude => &Claude,
            AgentKind::Codex => &Codex,
            AgentKind::Agy => &Agy,
        }
    }

    pub fn automatic(installed: impl Fn(AgentKind) -> bool) -> AgentKind {
        Self::AUTOMATIC
            .into_iter()
            .find(|kind| installed(*kind))
            .unwrap_or(AgentKind::Omp)
    }

    /// The agent recorded on a master or rexompTab; the oldest records name none and ran omp.
    pub fn recorded(name: Option<&str>) -> Result<AgentKind, String> {
        name.map_or(Ok(AgentKind::Omp), Self::parse)
    }
}

pub trait Agent {
    fn kind(&self) -> AgentKind;
    fn installed(&self) -> bool;
    fn package(&self, data: &Path) -> io::Result<PathBuf>;
    fn argv(&self, launch: &Launch<'_>) -> Vec<String>;
    fn model(&self, settings: &ModelSettings<'_>) -> ModelArgs;
    fn prompt(&self, role: Role) -> &'static str;
    fn words(&self, role: Role, package: &Path) -> AgentWords;
    /// Whether its own subagent tool runs `agent`, called from `cwd`, on the model, the effort and
    /// the instructions it names. One it does not take is started with `rexomp sub`.
    fn takes(&self, _agent: &NativeAgent, _cwd: &Path) -> bool {
        false
    }
    /// The files it reads `agents` from, by path; none when its command line holds them.
    fn native_files(&self, _agents: &[NativeAgent]) -> Vec<(String, String)> {
        Vec::new()
    }
    fn transcript_entries(&self, line: &Value) -> Vec<TranscriptEntry>;
}

pub struct Launch<'a> {
    pub role: Role,
    pub package: &'a Path,
    pub prompt: &'a Path,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    /// No approval prompts, for an agent nobody watches: rexomp's own guards limit it.
    pub unattended: bool,
    /// Whether the harness's own subagents stay on.
    pub native_subagents: bool,
    /// The types its own subagent tool gets.
    pub natives: Option<&'a Natives>,
    pub start: Start<'a>,
}

impl Launch<'_> {
    /// The line of an agent that rexomp runs through `rexomp <command>`.
    pub(crate) fn runner(
        &self,
        command: &str,
        resume: Option<&str>,
        message: Option<&str>,
    ) -> Vec<String> {
        let prompt = self.prompt.display().to_string();
        let package = self.package.display().to_string();
        ["rexomp", command]
            .into_iter()
            .chain(
                [
                    ("--role", Some(self.role.name())),
                    ("--prompt", Some(prompt.as_str())),
                    ("--package", Some(package.as_str())),
                    ("--model", self.model),
                    ("--effort", self.effort),
                    ("--resume", resume),
                    ("--message", message),
                ]
                .into_iter()
                .filter_map(|(flag, value)| value.map(|value| [flag, value]))
                .flatten(),
            )
            .map(str::to_owned)
            .collect()
    }
}

pub struct ModelSettings<'a> {
    pub requested: Option<&'a str>,
    pub omp: &'a str,
    /// `agents.<kind>.models.<role>` and `agents.<kind>.effort.<role>`, for the agents that have them.
    pub configured: ModelArgs,
    pub runner: &'a dyn Runner,
    pub deadline: Duration,
    pub cache: &'a RolesCache,
}

impl ModelSettings<'_> {
    pub(crate) fn chosen(&self) -> ModelArgs {
        ModelArgs {
            model: self
                .requested
                .map(str::to_owned)
                .or_else(|| self.configured.model.clone()),
            effort: self.configured.effort.clone(),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ModelArgs {
    pub model: Option<String>,
    pub effort: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Start<'a> {
    New {
        message: Option<&'a str>,
    },
    Resume {
        session_file: &'a str,
        message: Option<&'a str>,
    },
}

#[derive(Clone, PartialEq, Debug)]
pub enum TranscriptEntry {
    Model(String),
    ModelChange(String),
    Effort(String),
    Todo(Value),
    Usage {
        tokens: u64,
        cost: f64,
        message: Option<String>,
    },
    Report(String),
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use rexomp_exec::System;

    use super::omp::roles::RolesCache;
    use serde_json::json;

    use super::{AgentKind, ModelArgs, ModelSettings, TranscriptEntry};

    #[test]
    fn codex_and_agy_are_never_picked_automatically() {
        assert_eq!(AgentKind::automatic(|_| true), AgentKind::Omp);
        assert_eq!(
            AgentKind::automatic(|kind| kind != AgentKind::Omp),
            AgentKind::Claude
        );
        assert_eq!(
            AgentKind::automatic(|kind| matches!(kind, AgentKind::Codex | AgentKind::Agy)),
            AgentKind::Omp
        );
    }

    #[test]
    fn a_record_without_an_agent_is_omp_s_and_a_removed_one_is_an_error() {
        assert_eq!(AgentKind::recorded(None), Ok(AgentKind::Omp));
        assert_eq!(AgentKind::recorded(Some("agy")), Ok(AgentKind::Agy));
        assert!(
            AgentKind::recorded(Some("command"))
                .unwrap_err()
                .contains("removed in rexomp 1.60.0")
        );
    }

    #[test]
    fn a_transcript_names_the_effort_that_runs() {
        let efforts = |kind: AgentKind, line: serde_json::Value| -> Vec<String> {
            kind.agent()
                .transcript_entries(&line)
                .into_iter()
                .filter_map(|entry| match entry {
                    TranscriptEntry::Effort(effort) => Some(effort),
                    _ => None,
                })
                .collect()
        };
        for (kind, line) in [
            (
                AgentKind::Omp,
                json!({"type": "thinking_level_change", "thinkingLevel": "high", "configured": null}),
            ),
            (
                AgentKind::Claude,
                json!({"type": "assistant", "effort": "high", "message": {"role": "assistant", "model": "m"}}),
            ),
            (
                AgentKind::Codex,
                json!({"type": "turn_context", "payload": {"model": "m", "effort": "high"}}),
            ),
        ] {
            assert_eq!(efforts(kind, line), ["high"], "{kind:?}");
        }
    }

    #[test]
    fn a_requested_model_wins_over_the_configured_one_and_keeps_its_effort() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = RolesCache::new(tmp.path().join("roles.json"), Path::new("/"), 0);
        let chosen = |kind: AgentKind, requested| {
            kind.agent().model(&ModelSettings {
                requested,
                omp: "",
                configured: ModelArgs {
                    model: Some("configured".to_owned()),
                    effort: Some("high".to_owned()),
                },
                runner: &System,
                deadline: Duration::ZERO,
                cache: &cache,
            })
        };
        [AgentKind::Claude, AgentKind::Codex, AgentKind::Agy]
            .into_iter()
            .for_each(|kind| {
                [(None, "configured"), (Some("asked"), "asked")]
                    .into_iter()
                    .for_each(|(requested, model)| {
                        assert_eq!(
                            chosen(kind, requested),
                            ModelArgs {
                                model: Some(model.to_owned()),
                                effort: Some("high".to_owned()),
                            }
                        );
                    });
            });
    }
}
