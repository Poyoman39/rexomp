//! Agent adapters of rexomp (architecture §14).

pub mod agent;
pub mod omp;
pub mod prompt;

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rexomp_exec::Runner;
use serde_json::Value;

use omp::Omp;
use omp::roles::RolesCache;
use prompt::Role;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AgentKind {
    Omp,
}

impl AgentKind {
    const ALL: [AgentKind; 1] = [AgentKind::Omp];

    pub fn name(self) -> &'static str {
        match self {
            AgentKind::Omp => "omp",
        }
    }

    pub fn from_name(name: &str) -> Option<AgentKind> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    pub fn agent(self) -> &'static dyn Agent {
        match self {
            AgentKind::Omp => &Omp,
        }
    }

    pub fn resolve(configured: Option<AgentKind>) -> AgentKind {
        configured
            .or_else(|| Self::ALL.into_iter().find(|kind| kind.agent().installed()))
            .unwrap_or(AgentKind::Omp)
    }

    fn on_path(program: &str) -> bool {
        std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|dir| {
                fs::metadata(dir.join(program))
                    .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            })
        })
    }
}

pub trait Agent {
    fn kind(&self) -> AgentKind;
    fn installed(&self) -> bool;
    fn package(&self, data: &Path) -> io::Result<PathBuf>;
    fn argv(&self, launch: &Launch<'_>) -> Vec<String>;
    fn model(&self, settings: &ModelSettings<'_>) -> Option<String>;
    fn prompt(&self, role: Role) -> &'static str;
    fn transcript_entries(&self, line: &Value) -> Vec<TranscriptEntry>;
}

pub struct Launch<'a> {
    pub role: Role,
    pub package: &'a Path,
    pub prompt: &'a Path,
    pub model: Option<&'a str>,
    pub start: Start<'a>,
}

pub struct ModelSettings<'a> {
    pub requested: Option<&'a str>,
    pub omp: &'a str,
    pub runner: &'a dyn Runner,
    pub deadline: Duration,
    pub cache: &'a RolesCache,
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
    Usage { tokens: u64, cost: f64 },
    Report(String),
}
