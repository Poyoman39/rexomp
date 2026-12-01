//! What a source delivers (§18.4): records, free `meta` values for templates, or text or lines,
//! with when it was fetched and whether it is stale.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub type Record = Map<String, Value>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceData {
    #[serde(default)]
    pub items: Vec<Record>,
    #[serde(default)]
    pub meta: Record,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Unix milliseconds of the last successful fetch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fetched_at: Option<u64>,
    /// The last fetch failed, or the data is older than twice its period.
    #[serde(default)]
    pub stale: bool,
    #[serde(default)]
    pub refreshing: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SourceData {
    /// The command source protocol: `{items, meta, shape}`, a bare array (records),
    /// `{"text": …}`, or text lines for `shape = "lines"`.
    pub fn parse(output: &str, lines: bool) -> Result<SourceData, String> {
        if lines {
            let items = output
                .lines()
                .map(|line| {
                    let mut record = Record::new();
                    record.insert("line".to_owned(), Value::String(line.to_owned()));
                    record
                })
                .collect();
            return Ok(SourceData {
                items,
                ..SourceData::default()
            });
        }
        let value: Value =
            serde_json::from_str(output.trim()).map_err(|e| format!("not JSON: {e}"))?;
        match value {
            Value::Array(items) => Ok(SourceData {
                items: Self::records(items)?,
                ..SourceData::default()
            }),
            Value::Object(mut object) => {
                if let Some(Value::String(text)) = object.get("text")
                    && !object.contains_key("items")
                {
                    return Ok(SourceData {
                        text: Some(text.clone()),
                        ..SourceData::default()
                    });
                }
                let items = match object.remove("items") {
                    Some(Value::Array(items)) => Self::records(items)?,
                    Some(_) => return Err("`items` must be an array of objects".to_owned()),
                    None => Vec::new(),
                };
                let meta = match object.remove("meta") {
                    Some(Value::Object(meta)) => meta,
                    Some(_) => return Err("`meta` must be an object".to_owned()),
                    // A plain object without `items` is all meta (the deploy contract's shape).
                    None if items.is_empty() => object,
                    None => Record::new(),
                };
                Ok(SourceData {
                    items,
                    meta,
                    ..SourceData::default()
                })
            }
            _ => Err("expected a JSON object or array".to_owned()),
        }
    }

    fn records(items: Vec<Value>) -> Result<Vec<Record>, String> {
        items
            .into_iter()
            .enumerate()
            .map(|(i, item)| match item {
                Value::Object(record) => Ok(record),
                // A scalar item is a record with one `value` field.
                other @ (Value::String(_) | Value::Number(_) | Value::Bool(_)) => {
                    let mut record = Record::new();
                    record.insert("value".to_owned(), other);
                    Ok(record)
                }
                _ => Err(format!("items[{i}]: expected an object")),
            })
            .collect()
    }
}

/// A dotted path into a JSON value: `meta.prod.sha`, `items.0.title`.
pub fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.')
        .filter(|p| !p.is_empty())
        .try_fold(value, |current, segment| match current {
            Value::Object(map) => map.get(segment),
            Value::Array(items) => segment.parse::<usize>().ok().and_then(|i| items.get(i)),
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::SourceData;

    #[test]
    fn parses_every_protocol_shape() {
        let full = SourceData::parse(r#"{"items": [{"pr": 1}], "meta": {"n": 2}}"#, false).unwrap();
        assert_eq!((full.items.len(), full.meta["n"].as_u64()), (1, Some(2)));
        assert_eq!(
            SourceData::parse(r#"[{"a": 1}, "x"]"#, false)
                .unwrap()
                .items[1]["value"],
            "x"
        );
        assert_eq!(
            SourceData::parse(r##"{"text": "# hi"}"##, false)
                .unwrap()
                .text
                .as_deref(),
            Some("# hi")
        );
        let deploy = SourceData::parse(r#"{"prod": {"sha": "abc"}, "ahead": 3}"#, false).unwrap();
        assert_eq!(deploy.meta["prod"]["sha"], "abc");
        assert_eq!(SourceData::parse("a\nb\n", true).unwrap().items.len(), 2);
        assert!(SourceData::parse("nope", false).is_err());
        assert!(SourceData::parse(r#"{"items": 3}"#, false).is_err());
    }
}
