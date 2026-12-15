//! `journal.jsonl` of applied ops and `applied.idx`, the ids of the last 100 k applied ops (§12.5).

use std::collections::{HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use rexomp_domain::ids::OpId;
use rexomp_domain::ops::Intent;
use serde::{Deserialize, Serialize};

use crate::error::{At, Result};
use rexomp_exec::atomic::Atomic;

/// One line of the journal: `{seq, changed, id, at, client, op}`.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub seq: u64,
    /// Whether the op changed its file. Only those are replayed, and a replay always rewrites the
    /// file: its markdown may already be on disk when the crash came before `memory.json`.
    #[serde(default = "Entry::changed_by_default")]
    pub changed: bool,
    #[serde(flatten)]
    pub intent: Intent,
}

impl Entry {
    fn changed_by_default() -> bool {
        true
    }
}

pub struct JournalRead {
    pub entries: Vec<Entry>,
    /// Length of the complete lines; a torn last line (crash mid-append) lies past it.
    pub valid_len: u64,
    pub torn: bool,
}

pub struct Journal;

impl Journal {
    pub fn read(path: &Path) -> Result<JournalRead> {
        let bytes = match fs::read(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
            other => other.at(path)?,
        };
        let mut read = JournalRead {
            entries: Vec::new(),
            valid_len: 0,
            torn: false,
        };
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            let Some(end) = rest.iter().position(|byte| *byte == b'\n') else {
                read.torn = true;
                break;
            };
            let Ok(entry) = serde_json::from_slice::<Entry>(&rest[..end]) else {
                read.torn = true;
                break;
            };
            read.entries.push(entry);
            read.valid_len += end as u64 + 1;
            rest = &rest[end + 1..];
        }
        Ok(read)
    }

    /// The last complete entry, reading only the file's tail.
    pub fn last(path: &Path) -> Result<Option<Entry>> {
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
        Ok(tail
            .split(|byte| *byte == b'\n')
            .rev()
            .find_map(|line| serde_json::from_slice::<Entry>(line).ok()))
    }

    pub fn encode(entry: &Entry) -> serde_json::Result<Vec<u8>> {
        let mut line = serde_json::to_vec(entry)?;
        line.push(b'\n');
        Ok(line)
    }
}

pub struct AppliedIndex {
    ids: HashSet<OpId>,
    order: VecDeque<OpId>,
    /// Commit counter when the index was saved, so it survives the journal's rotation.
    pub last_seq: u64,
}

impl AppliedIndex {
    pub const CAPACITY: usize = if cfg!(test) { 1_000 } else { 100_000 };

    pub fn load(path: &Path) -> Result<AppliedIndex> {
        let mut index = AppliedIndex {
            ids: HashSet::new(),
            order: VecDeque::new(),
            last_seq: 0,
        };
        let text = match fs::read_to_string(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(index),
            other => other.at(path)?,
        };
        for line in text.lines() {
            if let Some(seq) = line.strip_prefix("seq ") {
                index.last_seq = seq.parse().unwrap_or(0);
            } else if let Ok(id) = line.parse() {
                index.insert(id);
            }
        }
        Ok(index)
    }

    pub fn contains(&self, id: OpId) -> bool {
        self.ids.contains(&id)
    }

    pub fn insert(&mut self, id: OpId) {
        if !self.ids.insert(id) {
            return;
        }
        self.order.push_back(id);
        if self.order.len() > Self::CAPACITY
            && let Some(oldest) = self.order.pop_front()
        {
            self.ids.remove(&oldest);
        }
    }

    pub fn save(&self, tmp_dir: &Path, path: &Path) -> Result<()> {
        let mut text = format!("seq {}\n", self.last_seq);
        for id in &self.order {
            text.push_str(&id.to_string());
            text.push('\n');
        }
        Atomic::write(tmp_dir, path, text.as_bytes()).at(path)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rexomp_domain::ids::OpId;

    use super::AppliedIndex;

    #[test]
    fn the_index_keeps_only_the_most_recent_ids_and_its_seq() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("applied.idx");
        let mut index = AppliedIndex::load(&path).unwrap();
        for n in 0..=AppliedIndex::CAPACITY as u64 {
            index.insert(OpId::next(n, 0, None));
        }
        index.last_seq = 42;
        index.save(dir.path(), &path).unwrap();

        let loaded = AppliedIndex::load(&path).unwrap();
        assert_eq!(loaded.last_seq, 42);
        assert!(!loaded.contains(OpId::next(0, 0, None)));
        assert!(loaded.contains(OpId::next(AppliedIndex::CAPACITY as u64, 0, None)));
        assert!(fs::read_to_string(&path).unwrap().starts_with("seq 42\n"));
    }
}
