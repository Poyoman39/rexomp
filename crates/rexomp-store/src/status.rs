//! What `core status` shows, read from the state dir alone so it works with the core down (§5.1).

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use rexomp_domain::ids::OpId;
use serde::{Deserialize, Serialize};

use rexomp_exec::atomic::Atomic;
use crate::error::{At, Result};
use crate::intents::{Intents, RejectedIntent};
use crate::journal::{Entry, Journal};
use crate::paths::StateDir;

pub struct StatusReport {
    /// Pid the core leader wrote into `core.lock`; it may be dead.
    pub leader_pid: Option<u32>,
    pub pending: usize,
    pub oldest_pending: Option<OpId>,
    pub last_applied: Option<Entry>,
    pub rejected: Vec<(OpId, RejectedIntent)>,
    pub last_error: Option<String>,
}

pub struct CoreStatus;

impl CoreStatus {
    pub fn read(dir: &StateDir) -> Result<StatusReport> {
        let pending = Intents::list(dir)?;
        let last_applied = match Journal::last(&dir.journal())? {
            Some(entry) => Some(entry),
            None => Journal::last(&dir.journal_rotated())?,
        };
        Ok(StatusReport {
            leader_pid: Self::leader_pid(dir),
            pending: pending.len(),
            oldest_pending: pending.first().map(|file| file.id),
            last_applied,
            rejected: Intents::rejected(dir)?,
            last_error: Self::last_error(&dir.core_log())?,
        })
    }

    pub fn leader_pid(dir: &StateDir) -> Option<u32> {
        fs::read_to_string(dir.core_lock())
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    /// The last `ERROR` line of the core log, from its tail.
    fn last_error(path: &Path) -> Result<Option<String>> {
        const TAIL: u64 = 64 * 1024;
        let mut file = match File::open(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other.at(path)?,
        };
        let len = file.metadata().at(path)?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(TAIL)))
            .at(path)?;
        let mut tail = Vec::new();
        file.read_to_end(&mut tail).at(path)?;
        Ok(String::from_utf8_lossy(&tail)
            .lines()
            .rev()
            .find(|line| line.contains(" ERROR "))
            .map(str::to_owned))
    }
}

/// `core.spawn`: when a client last started a core, and how many starts in a row did not stay up.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct SpawnStamp {
    pub at: u64,
    pub attempts: u32,
}

impl SpawnStamp {
    pub fn read(dir: &StateDir) -> Option<SpawnStamp> {
        serde_json::from_slice(&fs::read(dir.spawn_stamp()).ok()?).ok()
    }

    pub fn write(self, dir: &StateDir) -> Result<()> {
        let path = dir.spawn_stamp();
        let bytes = serde_json::to_vec(&self).at(&path)?;
        Atomic::write(&dir.tmp(), &path, &bytes).at(&path)
    }

    /// Called by a core that started and drained: the next crash starts a fresh backoff.
    pub fn clear(dir: &StateDir) -> Result<()> {
        let path = dir.spawn_stamp();
        match fs::remove_file(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other.at(&path),
        }
    }
}
