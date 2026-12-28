//! Agent adapters of rexomp (architecture §14).

pub mod agent;
pub mod claude;
pub mod codex;
pub mod command;
pub mod omp;
pub mod prompt;

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rexomp_exec::Runner;
use serde_json::Value;

use claude::Claude;
use codex::Codex;
use command::Command;
use omp::Omp;
use omp::roles::RolesCache;
use prompt::{AgentWords, Role};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AgentKind {
    Omp,
    Claude,
    Codex,
    Command,
}

impl AgentKind {
    const ALL: [AgentKind; 4] = [
        AgentKind::Omp,
        AgentKind::Claude,
        AgentKind::Codex,
        AgentKind::Command,
    ];
    /// The kinds picked when `agent.kind` is unset, the first installed one first.
    const AUTOMATIC: [AgentKind; 2] = [AgentKind::Omp, AgentKind::Claude];

    pub fn name(self) -> &'static str {
        match self {
            AgentKind::Omp => "omp",
            AgentKind::Claude => "claude",
            AgentKind::Codex => "codex",
            AgentKind::Command => "command",
        }
    }

    pub fn from_name(name: &str) -> Option<AgentKind> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    pub fn agent(self) -> &'static dyn Agent {
        match self {
            AgentKind::Omp => &Omp,
            AgentKind::Claude => &Claude,
            AgentKind::Codex => &Codex,
            AgentKind::Command => &Command,
        }
    }

    pub fn resolve(configured: Option<AgentKind>) -> AgentKind {
        configured
            .or_else(|| {
                Self::AUTOMATIC
                    .into_iter()
                    .find(|kind| kind.agent().installed())
            })
            .unwrap_or(AgentKind::Omp)
    }

    pub fn recorded(name: Option<&str>) -> AgentKind {
        name.and_then(Self::from_name).unwrap_or(AgentKind::Omp)
    }
}

pub trait Agent {
    fn kind(&self) -> AgentKind;
    fn installed(&self) -> bool;
    fn package(&self, data: &Path) -> io::Result<PathBuf>;
    fn argv(&self, launch: &Launch<'_>) -> Vec<String>;
    fn model(&self, settings: &ModelSettings<'_>) -> ModelArgs;
    fn prompt(&self, role: Role) -> &'static str;
    fn words(&self, package: &Path) -> AgentWords;
    fn transcript_entries(&self, line: &Value) -> Vec<TranscriptEntry>;
}

pub struct Launch<'a> {
    pub role: Role,
    pub package: &'a Path,
    pub prompt: &'a Path,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub start: Start<'a>,
    pub command: &'a [String],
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
    use super::{AgentKind, ModelArgs, ModelSettings};

    #[test]
    fn codex_is_used_only_when_configured() {
        assert_eq!(AgentKind::from_name("codex"), Some(AgentKind::Codex));
        assert_eq!(AgentKind::resolve(Some(AgentKind::Codex)), AgentKind::Codex);
        assert!(!AgentKind::AUTOMATIC.contains(&AgentKind::Codex));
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
        [AgentKind::Claude, AgentKind::Codex]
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
