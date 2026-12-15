//! Schema migrations, N to N+1 in order at load (§12.5).

use std::fs;
use std::io;

use rexomp_domain::state::Doc;
use serde_json::Value;

use crate::error::{At, Result};
use crate::paths::StateDir;

/// Upgrades one file's JSON from the schema at its index + 1 to the next.
pub type Step = fn(Doc, Value) -> Value;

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
            value = step(doc, value);
            let Value::Object(fields) = &mut value else {
                return Err("a migration step returned a non-object".to_owned());
            };
            fields.insert("schema".to_owned(), Value::from(index as u64 + 2));
        }
        Ok(value)
    }

    fn rexomp_tabs_key(doc: Doc, mut value: Value) -> Value {
        if matches!(doc, Doc::RexompTabs)
            && let Some(tabs) = value
                .as_object_mut()
                .and_then(|fields| fields.remove("workers"))
        {
            value["rexomp_tabs"] = tabs;
        }
        value
    }

    pub fn state_dir(dir: &StateDir) -> Result<()> {
        let legacy = dir.path().join("workers.json");
        let current = dir.doc(Doc::RexompTabs);
        if current.exists() {
            return Ok(());
        }
        match fs::rename(&legacy, &current) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other.at(&legacy),
        }
    }
}

#[cfg(test)]
mod tests {
    use rexomp_domain::state::Doc;
    use serde_json::{Value, json};

    use super::{Migrate, Step};

    fn rename_title(_: Doc, mut value: Value) -> Value {
        if let Some(text) = value.as_object_mut().and_then(|v| v.remove("note")) {
            value["notes"] = json!({ "old": text });
        }
        value
    }

    fn add_marker(_: Doc, mut value: Value) -> Value {
        value["marker"] = json!(true);
        value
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
