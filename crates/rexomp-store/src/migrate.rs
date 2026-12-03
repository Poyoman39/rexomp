//! Schema migrations, N to N+1 in order at load (§12.5).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rexomp_domain::state::Doc;
use serde_json::Value;

use crate::atomic::Atomic;
use crate::error::{At, Result};
use crate::paths::StateDir;

/// Written once the journal and the rejected intents use the current op names; only a core
/// writes either, so they never need the rename again.
const RENAMED: &str = "names-migrated";

const OP_TYPES: &[(&str, &str)] = &[
    ("WorkerSpawned", "RexompTabSpawned"),
    ("WorkerTab", "RexompTabRexTab"),
    ("WorkerTabClosed", "RexompTabRexTabClosed"),
    ("WorkerRenamed", "RexompTabRenamed"),
    ("WorkerTranscript", "RexompTabTranscript"),
    ("WorkerWrapped", "RexompTabWrapped"),
];

/// Upgrades one file's JSON from the schema at its index + 1 to the next.
pub type Step = fn(Doc, Value) -> Result<Value, String>;

pub struct Migrate;

impl Migrate {
    /// Append a step here, with a fixture test, when a file shape changes.
    pub const STEPS: &'static [Step] = &[Self::rexomp_tabs_key];

    /// Schema this binary writes. A file with a newer one makes the store read-only.
    pub const SCHEMA: u64 = Self::STEPS.len() as u64 + 1;

    /// Runs `steps` from schema `from` up to `steps.len() + 1`.
    pub fn upgrade(doc: Doc, mut value: Value, from: u64, steps: &[Step]) -> Result<Value, String> {
        let start = usize::try_from(from.max(1) - 1).map_err(|e| e.to_string())?;
        for (index, step) in steps.iter().enumerate().skip(start) {
            value = step(doc, value)?;
            let Value::Object(fields) = &mut value else {
                return Err("a migration step returned a non-object".to_owned());
            };
            fields.insert("schema".to_owned(), Value::from(index as u64 + 2));
        }
        Ok(value)
    }

    fn rexomp_tabs_key(doc: Doc, mut value: Value) -> Result<Value, String> {
        if matches!(doc, Doc::RexompTabs)
            && let Some(tabs) = value
                .as_object_mut()
                .and_then(|fields| fields.remove("workers"))
        {
            value["rexomp_tabs"] = tabs;
        }
        Ok(value)
    }

    pub fn state_dir(dir: &StateDir) -> Result<()> {
        let legacy = dir.path().join("workers.json");
        let current = dir.doc(Doc::RexompTabs);
        if !current.exists() {
            match fs::rename(&legacy, &current) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                other => other.at(&legacy)?,
            }
        }
        // Clients of an older rexomp may still link intents with the old names.
        Self::json_files(&dir.intents())?
            .iter()
            .try_for_each(|path| Self::rewrite(dir, path, Self::intent))?;
        let renamed = dir.path().join(RENAMED);
        if renamed.exists() {
            return Ok(());
        }
        [dir.journal(), dir.journal_rotated()]
            .iter()
            .try_for_each(|path| Self::rewrite(dir, path, Self::journal))?;
        Self::json_files(&dir.rejected())?
            .iter()
            .try_for_each(|path| Self::rewrite(dir, path, Self::rejected))?;
        Atomic::write(&dir.tmp(), &renamed, b"").at(&renamed)
    }

    fn json_files(dir: &Path) -> Result<Vec<PathBuf>> {
        let paths = match fs::read_dir(dir) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            other => other
                .at(dir)?
                .map(|entry| entry.map(|entry| entry.path()).at(dir))
                .collect::<Result<Vec<_>>>()?,
        };
        Ok(paths
            .into_iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect())
    }

    fn rewrite(dir: &StateDir, path: &Path, upgrade: fn(&[u8]) -> Option<Vec<u8>>) -> Result<()> {
        let bytes = match fs::read(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            other => other.at(path)?,
        };
        upgrade(&bytes).map_or(Ok(()), |upgraded| {
            Atomic::write(&dir.tmp(), path, &upgraded).at(path)
        })
    }

    fn journal(bytes: &[u8]) -> Option<Vec<u8>> {
        let lines: Vec<(&[u8], Option<Vec<u8>>)> = bytes
            .split_inclusive(|byte| *byte == b'\n')
            .map(|line| (line, Self::journal_line(line)))
            .collect();
        lines
            .iter()
            .any(|(_, upgraded)| upgraded.is_some())
            .then(|| {
                lines
                    .into_iter()
                    .flat_map(|(line, upgraded)| upgraded.unwrap_or_else(|| line.to_vec()))
                    .collect()
            })
    }

    fn journal_line(line: &[u8]) -> Option<Vec<u8>> {
        let mut entry: Value = serde_json::from_slice(line.strip_suffix(b"\n")?).ok()?;
        Self::rename_intent(&mut entry)
            .then(|| serde_json::to_vec(&entry).ok())
            .flatten()
            .map(|encoded| [encoded.as_slice(), b"\n"].concat())
    }

    fn intent(bytes: &[u8]) -> Option<Vec<u8>> {
        let mut intent: Value = serde_json::from_slice(bytes).ok()?;
        Self::rename_intent(&mut intent)
            .then(|| serde_json::to_vec(&intent).ok())
            .flatten()
    }

    fn rejected(bytes: &[u8]) -> Option<Vec<u8>> {
        let mut record: Value = serde_json::from_slice(bytes).ok()?;
        record
            .get_mut("intent")
            .is_some_and(Self::rename_intent)
            .then(|| serde_json::to_vec_pretty(&record).ok())
            .flatten()
    }

    fn rename_intent(intent: &mut Value) -> bool {
        let op = intent.get_mut("op").is_some_and(Self::rename_op);
        let role = intent
            .get_mut("client")
            .and_then(|client| client.get_mut("role"))
            .is_some_and(Self::rename_role);
        op || role
    }

    fn rename_op(op: &mut Value) -> bool {
        let Some(fields) = op.as_object_mut() else {
            return false;
        };
        let Some(renamed) = fields
            .get("type")
            .and_then(Value::as_str)
            .and_then(|old| OP_TYPES.iter().find(|(from, _)| *from == old))
            .map(|(_, to)| *to)
        else {
            return false;
        };
        fields.insert("type".to_owned(), Value::from(renamed));
        if let Some(tab) = fields.remove("worker") {
            fields.insert("rexomp_tab".to_owned(), tab);
        }
        true
    }

    fn rename_role(role: &mut Value) -> bool {
        let renamed = role.as_str() == Some("worker");
        if renamed {
            *role = Value::from("rexomp_tab");
        }
        renamed
    }
}

#[cfg(test)]
mod tests {
    use rexomp_domain::state::Doc;
    use serde_json::{Value, json};

    use super::{Migrate, Step};

    fn rename_title(_: Doc, mut value: Value) -> Result<Value, String> {
        if let Some(text) = value.as_object_mut().and_then(|v| v.remove("note")) {
            value["notes"] = json!({ "old": text });
        }
        Ok(value)
    }

    fn add_marker(_: Doc, mut value: Value) -> Result<Value, String> {
        value["marker"] = json!(true);
        Ok(value)
    }

    const STEPS: &[Step] = &[rename_title, add_marker];

    #[test]
    fn upgrades_through_every_later_step_in_order() {
        let v1 = json!({"schema": 1, "seq": 4, "note": "x"});
        let v3 = Migrate::upgrade(Doc::DebugNotes, v1, 1, STEPS).unwrap();
        assert_eq!(
            v3,
            json!({"schema": 3, "seq": 4, "notes": {"old": "x"}, "marker": true})
        );

        let v2 = json!({"schema": 2, "seq": 4, "notes": {}});
        let from_v2 = Migrate::upgrade(Doc::DebugNotes, v2, 2, STEPS).unwrap();
        assert_eq!(
            from_v2,
            json!({"schema": 3, "seq": 4, "notes": {}, "marker": true})
        );
    }

    #[test]
    fn schema_2_moves_the_legacy_list_under_rexomp_tabs_only() {
        let v1 = json!({"schema": 1, "seq": 4, "workers": [{"slug": "s"}]});
        assert_eq!(
            Migrate::upgrade(Doc::RexompTabs, v1.clone(), 1, Migrate::STEPS).unwrap(),
            json!({"schema": 2, "seq": 4, "rexomp_tabs": [{"slug": "s"}]})
        );
        assert_eq!(
            Migrate::upgrade(Doc::Masters, v1, 1, Migrate::STEPS).unwrap(),
            json!({"schema": 2, "seq": 4, "workers": [{"slug": "s"}]})
        );
    }
}
