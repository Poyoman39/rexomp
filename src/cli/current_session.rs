//! The conversation an agent's TUI shows, in `sessions/<block>.json` of the state dir: the user may
//! change it inside the TUI, which only the agent's hooks and its own files tell. The runner follows
//! this file (§6.4).

use std::fs;
use std::io;
use std::path::PathBuf;

use rexomp_exec::atomic::Atomic;
use rexomp_store::paths::StateDir;
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct CurrentSession {
    pub id: String,
    /// A conversation may move to another file and keep its id.
    pub transcript: PathBuf,
}

impl CurrentSession {
    pub(super) fn folder(dir: &StateDir) -> PathBuf {
        dir.path().join("sessions")
    }

    pub(super) fn file_name(block: &str) -> String {
        format!("{block}.json")
    }

    fn file(dir: &StateDir, block: &str) -> PathBuf {
        Self::folder(dir).join(Self::file_name(block))
    }

    pub fn read(dir: &StateDir, block: &str) -> Option<CurrentSession> {
        serde_json::from_slice(&fs::read(Self::file(dir, block)).ok()?).ok()
    }

    /// Writes nothing when it is recorded already.
    pub fn record(&self, dir: &StateDir, block: &str) -> io::Result<()> {
        if Self::read(dir, block).as_ref() == Some(self) {
            return Ok(());
        }
        fs::create_dir_all(Self::folder(dir))?;
        fs::create_dir_all(dir.tmp())?;
        let text = serde_json::to_vec(self)?;
        Atomic::write(&dir.tmp(), &Self::file(dir, block), &text)
    }

    pub(super) fn forget(dir: &StateDir, block: &str) {
        let _ = fs::remove_file(Self::file(dir, block));
    }
}
