//! State files: `{"schema": N, "seq": n, ...}`, one per [`Doc`] (§12.5).

use std::fs::{self, File, Metadata};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use rexomp_domain::state::{Doc, State};
use serde_json::{Map, Value};

use crate::error::{At, Result, StoreError};
use crate::memory::MemoryFiles;
use crate::migrate::{Migrate, Step};
use crate::paths::StateDir;
use rexomp_exec::atomic::Atomic;

pub const DOCS: usize = Doc::ALL.len();

/// Identity of one version of a file: atomic writes always change the inode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FileStamp {
    ino: u64,
    mtime_ns: i64,
    len: u64,
}

impl FileStamp {
    fn of(meta: &Metadata) -> FileStamp {
        FileStamp {
            ino: meta.ino(),
            mtime_ns: meta.mtime().saturating_mul(1_000_000_000) + meta.mtime_nsec(),
            len: meta.len(),
        }
    }
}

pub struct Loaded {
    pub state: State,
    /// Commit counter at each file's last write; 0 when the file does not exist.
    pub seqs: [u64; DOCS],
    pub stamps: [Option<FileStamp>; DOCS],
    /// Files written by a newer rexomp: the store is read-only until it is upgraded.
    pub newer: Vec<Doc>,
}

pub struct StateFiles;

impl StateFiles {
    /// Loads every state file. With `write_migrations` (the core), upgraded files are written back,
    /// each keeping a `.bak` of its previous version; readers only upgrade in memory.
    pub fn load(dir: &StateDir, write_migrations: bool) -> Result<Loaded> {
        let mut loaded = Self::load_state(dir, write_migrations)?;
        loaded.state.memory = MemoryFiles::load(dir)?;
        Ok(loaded)
    }

    /// [`Self::load`] without the memory tree: `state.memory` stays empty.
    pub fn load_state(dir: &StateDir, write_migrations: bool) -> Result<Loaded> {
        Self::load_with(dir, write_migrations, Migrate::STEPS)
    }

    pub(crate) fn load_with(
        dir: &StateDir,
        write_migrations: bool,
        steps: &[Step],
    ) -> Result<Loaded> {
        let schema = steps.len() as u64 + 1;
        let mut loaded = Loaded {
            state: State::default(),
            seqs: [0; DOCS],
            stamps: [None; DOCS],
            newer: Vec::new(),
        };
        for doc in Doc::ALL {
            let path = dir.doc(doc);
            let Some((bytes, stamp)) = Self::read(&path)? else {
                continue;
            };
            let mut value: Value = serde_json::from_slice(&bytes).at(&path)?;
            let from = value["schema"].as_u64().unwrap_or(1);
            if from > schema {
                loaded.newer.push(doc);
            } else if from < schema {
                value = Migrate::upgrade(doc, value, from, steps).map_err(|reason| {
                    StoreError::Migrate {
                        path: path.clone(),
                        reason,
                    }
                })?;
                if write_migrations {
                    let backup = path.with_extension(format!("json.v{from}.bak"));
                    Atomic::write(&dir.tmp(), &backup, &bytes).at(&backup)?;
                    let upgraded = serde_json::to_vec_pretty(&value).at(&path)?;
                    Atomic::write(&dir.tmp(), &path, &upgraded).at(&path)?;
                }
            }
            loaded.seqs[doc.index()] = value["seq"].as_u64().unwrap_or(0);
            loaded.stamps[doc.index()] = Some(stamp);
            Self::decode(doc, value, &mut loaded.state).at(&path)?;
        }
        Ok(loaded)
    }

    pub fn stamps(dir: &StateDir) -> [Option<FileStamp>; DOCS] {
        Doc::ALL.map(|doc| {
            fs::metadata(dir.doc(doc))
                .ok()
                .map(|meta| FileStamp::of(&meta))
        })
    }

    pub fn encode(doc: Doc, state: &State, seq: u64) -> serde_json::Result<Vec<u8>> {
        let mut fields = Map::new();
        fields.insert("schema".to_owned(), Value::from(Migrate::SCHEMA));
        fields.insert("seq".to_owned(), Value::from(seq));
        match doc {
            Doc::Project => {
                if let Some(Value::Object(project)) = state
                    .project
                    .as_ref()
                    .map(serde_json::to_value)
                    .transpose()?
                {
                    fields.extend(project);
                }
            }
            Doc::Masters => {
                fields.insert("masters".to_owned(), serde_json::to_value(&state.masters)?);
            }
            Doc::RexompTabs => {
                fields.insert(
                    "rexomp_tabs".to_owned(),
                    serde_json::to_value(&state.rexomp_tabs)?,
                );
            }
            Doc::Panes => {
                fields.insert("panes".to_owned(), serde_json::to_value(&state.panes)?);
            }
            Doc::DebugNotes => {
                fields.insert(
                    "notes".to_owned(),
                    serde_json::to_value(&state.debug_notes)?,
                );
            }
            Doc::Memory => {
                fields.insert("done".to_owned(), serde_json::to_value(&state.done)?);
            }
            Doc::Subs => {
                fields.insert("subs".to_owned(), serde_json::to_value(&state.subs)?);
            }
            Doc::SideAgents => {
                fields.insert(
                    "side_agents".to_owned(),
                    serde_json::to_value(&state.side_agents)?,
                );
            }
        }
        let mut bytes = serde_json::to_vec_pretty(&Value::Object(fields))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    fn read(path: &Path) -> Result<Option<(Vec<u8>, FileStamp)>> {
        let mut file = match File::open(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other.at(path)?,
        };
        let stamp = FileStamp::of(&file.metadata().at(path)?);
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).at(path)?;
        Ok(Some((bytes, stamp)))
    }

    fn decode(doc: Doc, mut value: Value, state: &mut State) -> serde_json::Result<()> {
        let mut take = |key: &str| value.get_mut(key).map(Value::take).unwrap_or(Value::Null);
        match doc {
            Doc::Project => {
                if value.get("id").is_some() {
                    state.project = Some(serde_json::from_value(value)?);
                }
            }
            Doc::Masters => state.masters = Self::list(take("masters"))?,
            Doc::RexompTabs => state.rexomp_tabs = Self::list(take("rexomp_tabs"))?,
            // A row of a newer version's kind is no pane of this one.
            Doc::Panes => {
                state.panes = Self::list::<Value>(take("panes"))?
                    .into_iter()
                    .filter_map(|row| serde_json::from_value(row).ok())
                    .collect();
            }
            Doc::DebugNotes => {
                let notes = take("notes");
                if !notes.is_null() {
                    state.debug_notes = serde_json::from_value(notes)?;
                }
            }
            Doc::Memory => {
                let done = take("done");
                if !done.is_null() {
                    state.done = serde_json::from_value(done)?;
                }
            }
            Doc::Subs => {
                let subs = take("subs");
                if !subs.is_null() {
                    state.subs = serde_json::from_value(subs)?;
                }
            }
            Doc::SideAgents => state.side_agents = Self::list(take("side_agents"))?,
        }
        Ok(())
    }

    fn list<T: serde::de::DeserializeOwned>(value: Value) -> serde_json::Result<Vec<T>> {
        if value.is_null() {
            return Ok(Vec::new());
        }
        serde_json::from_value(value)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rexomp_domain::state::{Doc, State};
    use serde_json::{Value, json};

    use super::StateFiles;
    use crate::migrate::Step;
    use crate::paths::StateDir;

    fn wrap_notes(_: Doc, mut value: Value) -> Value {
        if let Some(notes) = value.get_mut("notes_v1").map(Value::take) {
            value["notes"] = notes;
        }
        value
    }

    #[test]
    fn state_round_trips_through_the_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        let mut state = State::default();
        state.debug_notes.insert("k".to_owned(), "v".to_owned());
        for doc in Doc::ALL {
            fs::write(dir.doc(doc), StateFiles::encode(doc, &state, 7).unwrap()).unwrap();
        }
        let loaded = StateFiles::load(&dir, false).unwrap();
        assert_eq!(loaded.state, state);
        assert_eq!(loaded.seqs, [7; Doc::ALL.len()]);
        assert!(loaded.newer.is_empty());
    }

    #[test]
    fn an_old_file_is_upgraded_with_a_backup_only_by_the_writer() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        let v1 = json!({"schema": 1, "seq": 3, "notes_v1": {"k": "v"}}).to_string();
        let path = dir.doc(Doc::DebugNotes);
        fs::write(&path, &v1).unwrap();
        let steps: &[Step] = &[wrap_notes];

        let read = StateFiles::load_with(&dir, false, steps).unwrap();
        assert_eq!(
            read.state.debug_notes.get("k").map(String::as_str),
            Some("v")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), v1);

        let written = StateFiles::load_with(&dir, true, steps).unwrap();
        assert_eq!(written.seqs[Doc::DebugNotes.index()], 3);
        let upgraded: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(upgraded["schema"], 2);
        let backup = path.with_extension("json.v1.bak");
        assert_eq!(fs::read_to_string(backup).unwrap(), v1);
    }

    #[test]
    fn a_pane_of_an_unknown_kind_is_left_out_not_fatal() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        let pane = |id: &str, kind: &str| {
            json!({"pane_id": id, "block": id, "anchor": "a", "kind": kind, "label": "",
                "state": "running", "created_at": 1})
        };
        let panes =
            json!({"schema": 2, "seq": 1, "panes": [pane("p1", "hologram"), pane("p2", "agent")]});
        fs::write(dir.doc(Doc::Panes), panes.to_string()).unwrap();
        let state = StateFiles::load(&dir, true).unwrap().state;
        let ids: Vec<&str> = state.panes.iter().map(|p| p.pane_id.as_str()).collect();
        assert_eq!(ids, ["p2"]);
    }

    #[test]
    fn a_newer_schema_is_reported_not_fatal() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        let future = json!({"schema": 99, "seq": 1, "notes": {"k": "v"}, "extra": 1});
        fs::write(dir.doc(Doc::DebugNotes), future.to_string()).unwrap();
        let loaded = StateFiles::load(&dir, true).unwrap();
        assert_eq!(loaded.newer, vec![Doc::DebugNotes]);
        assert_eq!(loaded.state.debug_notes.len(), 1);
    }
}
