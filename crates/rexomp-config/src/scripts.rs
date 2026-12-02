//! Project scripts (§7.5, E-P1): `~/.config/rexomp/projects/<project>/<name>.sh`, written by
//! `project script set` with history; they override the repo's `.rexomp/<name>.sh`.

use std::path::{Path, PathBuf};

use crate::history::Versioned;
use crate::load::Sources;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScriptName {
    /// Runs in each new worktree, in the rexompTab's Init pane.
    Init,
    /// Undoes what a killed init left behind.
    InitCleanup,
    /// Prints the deploy panel's JSON.
    Deploy,
}

impl ScriptName {
    pub const ALL: [ScriptName; 3] = [
        ScriptName::Init,
        ScriptName::InitCleanup,
        ScriptName::Deploy,
    ];

    pub fn name(self) -> &'static str {
        match self {
            ScriptName::Init => "init",
            ScriptName::InitCleanup => "init-cleanup",
            ScriptName::Deploy => "deploy",
        }
    }

    pub fn file_name(self) -> String {
        format!("{}.sh", self.name())
    }
}

impl std::str::FromStr for ScriptName {
    type Err = String;

    fn from_str(name: &str) -> Result<ScriptName, String> {
        ScriptName::ALL
            .into_iter()
            .find(|script| script.name() == name || script.file_name() == name)
            .ok_or_else(|| format!("unknown script {name}: init, init-cleanup or deploy"))
    }
}

pub struct ProjectScripts {
    dir: PathBuf,
}

impl ProjectScripts {
    /// `None` outside a project.
    pub fn new(sources: &Sources) -> Option<ProjectScripts> {
        let project = sources.project.as_ref()?;
        Some(ProjectScripts {
            dir: sources
                .config_home
                .join("rexomp")
                .join("projects")
                .join(&project.name),
        })
    }

    pub fn at(dir: impl Into<PathBuf>) -> ProjectScripts {
        ProjectScripts { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn file(&self, script: ScriptName) -> Versioned {
        Versioned::new(self.dir.join(script.file_name()))
    }
}
