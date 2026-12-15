use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{At, Result};
use crate::paths::StateDir;
use rexomp_exec::atomic::Atomic;

pub const SCHEMA: u32 = 1;

pub const FIRED_EVENTS: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FiredEvent {
    pub at_ms: u64,
    pub title: String,
    #[serde(default = "FiredEvent::master")]
    pub target: String,
}

impl FiredEvent {
    fn master() -> String {
        "master".to_owned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TriggerRecord {
    pub schema: u32,
    #[serde(default)]
    pub seen: Option<Vec<String>>,
    #[serde(default)]
    pub last_run_ms: Option<u64>,
    #[serde(default)]
    pub last_error: Option<String>,
    #[serde(default)]
    pub fired: u64,
    #[serde(default)]
    pub fired_since: u64,
    #[serde(default)]
    pub events: Vec<FiredEvent>,
}

impl Default for TriggerRecord {
    fn default() -> TriggerRecord {
        TriggerRecord {
            schema: SCHEMA,
            seen: None,
            last_run_ms: None,
            last_error: None,
            fired: 0,
            fired_since: 0,
            events: Vec::new(),
        }
    }
}

impl TriggerRecord {
    pub fn fired_in(&self, session: u64) -> u64 {
        if self.fired_since == session {
            self.fired
        } else {
            0
        }
    }

    pub fn file(dir: &StateDir, id: &str) -> PathBuf {
        dir.triggers().join(format!("{id}.json"))
    }

    pub fn read(dir: &StateDir, id: &str) -> TriggerRecord {
        fs::read_to_string(Self::file(dir, id))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn remove(dir: &StateDir, id: &str) -> Result<()> {
        let path = Self::file(dir, id);
        match fs::remove_file(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            removed => removed.at(&path),
        }
    }

    pub fn write(&self, dir: &StateDir, id: &str) -> Result<()> {
        let path = Self::file(dir, id);
        let parent = dir.triggers();
        fs::create_dir_all(&parent).at(&parent)?;
        fs::create_dir_all(dir.tmp()).at(&dir.tmp())?;
        let bytes = serde_json::to_vec_pretty(self).at(&path)?;
        Atomic::write(&dir.tmp(), &path, &bytes).at(&path)
    }
}

pub fn hash_output(output: &str) -> String {
    Sha256::digest(output.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
