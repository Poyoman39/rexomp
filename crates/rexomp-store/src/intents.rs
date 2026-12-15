//! Create-only intent files `intents/<op-id>.json`, the only write path of clients (§5.1, §12.5).

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Mutex;

use rexomp_domain::clock::Clock;
use rexomp_domain::ids::OpId;
use rexomp_domain::ops::{ClientInfo, Intent, Op};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use serde_json::error::Category;

use crate::clock::Millis;
use crate::error::{At, Result};
use crate::paths::StateDir;
use rexomp_exec::atomic::Atomic;

/// This process's last id, so ids are monotonic per client.
static LAST_ID: Mutex<Option<OpId>> = Mutex::new(None);

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PendingFile {
    pub id: OpId,
    pub path: PathBuf,
}

/// What an intent file holds, as far as this binary understands it.
#[derive(Debug)]
pub enum IntentFile {
    Intent(Box<Intent>),
    /// Valid JSON with an op this binary does not know: written by a newer rexomp.
    Unknown {
        error: String,
    },
    /// Not JSON at all; intents are linked complete, so it was not written by rexomp.
    Corrupt {
        error: String,
    },
}

/// `intents/rejected/<op-id>.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RejectedIntent {
    pub reason: String,
    pub rejected_at: u64,
    pub intent: Value,
}

pub struct Intents;

impl Intents {
    /// Pending intents in id order. Other names (none expected) are ignored.
    pub fn list(dir: &StateDir) -> Result<Vec<PendingFile>> {
        let intents = dir.intents();
        let entries = match fs::read_dir(&intents) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            other => other.at(&intents)?,
        };
        let mut pending = Vec::new();
        for entry in entries {
            let entry = entry.at(&intents)?;
            let name = entry.file_name();
            let Some(id) = name
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|stem| stem.parse::<OpId>().ok())
            else {
                continue;
            };
            pending.push(PendingFile {
                id,
                path: entry.path(),
            });
        }
        pending.sort_by_key(|file| file.id);
        Ok(pending)
    }

    /// Appends `op` and returns once it is durable. Its id sorts after every pending intent, so an
    /// op made after reading the overlay sorts after everything that read saw.
    pub fn append(dir: &StateDir, clock: &dyn Clock, client: ClientInfo, op: Op) -> Result<Intent> {
        dir.create()?;
        let seen = Self::list(dir)?.last().map(|file| file.id);
        let mut last = LAST_ID
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = clock.millis();
        loop {
            let floor = (*last).max(seen);
            let intent = Intent {
                id: OpId::next(now, fastrand::u128(..), floor),
                at: now,
                client: client.clone(),
                op: op.clone(),
            };
            *last = Some(intent.id);
            let path = dir.intents().join(format!("{}.json", intent.id));
            let bytes = serde_json::to_vec(&intent).at(&path)?;
            match Atomic::create_new(&dir.tmp(), &path, &bytes) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                other => other.at(&path)?,
            }
            return Ok(intent);
        }
    }

    /// Links an intent whose id the caller derived from its source, so queueing it twice is a
    /// no-op: `false` when that id is already pending.
    pub fn link(dir: &StateDir, intent: &Intent) -> Result<bool> {
        dir.create()?;
        let path = dir.intents().join(format!("{}.json", intent.id));
        let bytes = serde_json::to_vec(intent).at(&path)?;
        match Atomic::create_new(&dir.tmp(), &path, &bytes) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            other => other.at(&path).map(|()| true),
        }
    }

    /// `None` when the file is gone: the core applied it meanwhile.
    pub fn read(file: &PendingFile) -> Result<Option<IntentFile>> {
        let bytes = match fs::read(&file.path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other.at(&file.path)?,
        };
        Ok(Some(match serde_json::from_slice::<Intent>(&bytes) {
            Ok(intent) if intent.id == file.id => IntentFile::Intent(Box::new(intent)),
            Ok(intent) => IntentFile::Corrupt {
                error: format!("its id {} does not match its file name", intent.id),
            },
            Err(error) if error.classify() == Category::Data && Self::newer_op(&bytes) => {
                IntentFile::Unknown {
                    error: error.to_string(),
                }
            }
            Err(error) => IntentFile::Corrupt {
                error: error.to_string(),
            },
        }))
    }

    /// A well-formed intent whose op is tagged but unreadable: a newer op, not garbage.
    fn newer_op(bytes: &[u8]) -> bool {
        #[derive(Deserialize)]
        struct Envelope {
            #[serde(rename = "id")]
            _id: OpId,
            op: Value,
        }
        serde_json::from_slice::<Envelope>(bytes)
            .is_ok_and(|envelope| envelope.op["type"].is_string())
    }

    /// Rejected intents in id order.
    pub fn rejected(dir: &StateDir) -> Result<Vec<(OpId, RejectedIntent)>> {
        Self::rejected_files(dir)?
            .into_iter()
            .map(|(id, path)| {
                let record = serde_json::from_slice(&fs::read(&path).at(&path)?).at(&path)?;
                Ok((id, record))
            })
            .collect()
    }

    /// Deletes all but the `kept` newest rejected intents.
    pub(crate) fn prune_rejected(dir: &StateDir, kept: usize) -> Result<()> {
        let files = Self::rejected_files(dir)?;
        let excess = files.len().saturating_sub(kept);
        for (_, path) in files.into_iter().take(excess) {
            match fs::remove_file(&path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    return Err(error).at(&path);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn rejected_files(dir: &StateDir) -> Result<Vec<(OpId, PathBuf)>> {
        let rejected_dir = dir.rejected();
        let entries = match fs::read_dir(&rejected_dir) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            other => other.at(&rejected_dir)?,
        };
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry.at(&rejected_dir)?;
            let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|stem| stem.parse::<OpId>().ok())
            else {
                continue;
            };
            files.push((id, entry.path()));
        }
        files.sort_by_key(|(id, _)| *id);
        Ok(files)
    }
}
