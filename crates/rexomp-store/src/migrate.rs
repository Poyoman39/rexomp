//! Schema migrations, N to N+1 in order at load (§12.5).

use rexomp_domain::state::Doc;
use serde_json::Value;

/// Upgrades one file's JSON from the schema at its index + 1 to the next.
pub type Step = fn(Doc, Value) -> Result<Value, String>;

pub struct Migrate;

impl Migrate {
    /// Append a step here, with a fixture test, when a file shape changes.
    pub const STEPS: &'static [Step] = &[];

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
}
