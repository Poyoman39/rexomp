use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rexomp_agent::AgentKind;
use rexomp_exec::atomic::Atomic;
use rexomp_store::paths::StateDir;

const KEPT: Duration = Duration::from_secs(30 * 24 * 3600);

/// What the hook remembers of one agent session between two events: each runs in its own process.
pub struct SessionFiles {
    agent: AgentKind,
    tmp: PathBuf,
    root: PathBuf,
}

impl SessionFiles {
    /// `None` for an id that is not a plain file name.
    pub fn new(dir: &StateDir, agent: AgentKind, session_id: &str) -> Option<SessionFiles> {
        Self::is_plain(session_id).then(|| SessionFiles {
            agent,
            tmp: dir.tmp(),
            root: Self::all(dir, agent).join(session_id),
        })
    }

    pub fn is_plain(id: &str) -> bool {
        !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }

    fn all(dir: &StateDir, agent: AgentKind) -> PathBuf {
        dir.path().join(format!("{}-hooks", agent.name()))
    }

    /// The name of the log of what the hook starts.
    pub fn log(&self) -> String {
        format!("{}-hook.log", self.agent.name())
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    pub fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.path(name)).ok()
    }

    pub fn write(&self, name: &str, text: &str) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        fs::create_dir_all(&self.tmp)?;
        Atomic::write(&self.tmp, &self.path(name), text.as_bytes())
    }

    pub fn names(&self) -> Vec<String> {
        fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect()
    }

    /// Drops the files of sessions untouched for a month.
    pub fn prune(dir: &StateDir, agent: AgentKind) {
        let old = |path: &Path| {
            fs::metadata(path)
                .and_then(|meta| meta.modified())
                .is_ok_and(|time| time.elapsed().is_ok_and(|age| age > KEPT))
        };
        fs::read_dir(Self::all(dir, agent))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| old(path))
            .for_each(|path| {
                let _ = fs::remove_dir_all(path);
            });
    }
}
