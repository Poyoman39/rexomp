use std::borrow::Cow;
use std::collections::HashMap;

use rexomp_domain::expr::{Scope, Value as ExprValue};
use serde_json::Value;

use crate::data::{Record, SourceData, lookup_record};
use crate::format::Vars;

fn to_expr(value: &Value) -> ExprValue {
    match value {
        Value::Null => ExprValue::Null,
        Value::Bool(b) => ExprValue::Bool(*b),
        Value::Number(n) => ExprValue::Num(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => ExprValue::Str(s.clone()),
        other => ExprValue::Str(other.to_string()),
    }
}

pub(super) struct Screen {
    pub(super) width: u16,
    pub(super) height: u16,
    pub(super) need: u16,
}

impl Scope for Screen {
    fn get(&self, path: &str) -> ExprValue {
        match path {
            "width" => ExprValue::Num(f64::from(self.width)),
            "height" => ExprValue::Num(f64::from(self.height)),
            "need" => ExprValue::Num(f64::from(self.need)),
            _ => ExprValue::Null,
        }
    }
}

pub(super) struct RowScope<'a> {
    pub(super) row: &'a Record,
    pub(super) now: u64,
}

impl Scope for RowScope<'_> {
    fn get(&self, path: &str) -> ExprValue {
        if path == "now" {
            return ExprValue::Num(self.now as f64);
        }
        let path = path.strip_prefix("row.").unwrap_or(path);
        lookup_record(self.row, path).map_or(ExprValue::Null, |value| to_expr(&value))
    }
}

pub(super) struct PanelScope<'a> {
    pub(super) data: &'a SourceData,
}

impl Scope for PanelScope<'_> {
    fn get(&self, path: &str) -> ExprValue {
        match path {
            "count" | "items" => ExprValue::Num(self.data.items.len() as f64),
            "stale" => ExprValue::Bool(self.data.stale),
            _ => path
                .strip_prefix("meta.")
                .and_then(|p| lookup_record(&self.data.meta, p))
                .map_or(ExprValue::Null, |value| to_expr(&value)),
        }
    }
}

/// Row fields first, then the panel's.
pub(super) struct Either<'a> {
    pub(super) row: Option<&'a Record>,
    pub(super) data: &'a SourceData,
}

impl Scope for Either<'_> {
    fn get(&self, path: &str) -> ExprValue {
        if let Some(row) = self.row
            && let Some(value) = lookup_record(row, path.strip_prefix("row.").unwrap_or(path))
        {
            return to_expr(&value);
        }
        PanelScope { data: self.data }.get(path)
    }
}

/// Template variables of a panel, a row, and every source.
pub(super) struct PanelVars<'a> {
    pub(super) all: &'a HashMap<String, SourceData>,
    pub(super) panel: Option<&'a SourceData>,
    pub(super) row: Option<&'a Record>,
    pub(super) project: &'a str,
    pub(super) now: u64,
    pub(super) width: u16,
    pub(super) hidden: usize,
    pub(super) filter: &'a str,
    pub(super) keys: &'static str,
}

impl Vars for PanelVars<'_> {
    fn value(&self, path: &str) -> Value {
        if let Some(rest) = path.strip_prefix("source:") {
            let (id, inner) = rest.split_once('/').unwrap_or((rest, ""));
            let Some(data) = self
                .all
                .get(&format!("builtin:{id}"))
                .or_else(|| self.all.get(&format!("command:{id}")))
            else {
                return Value::Null;
            };
            if inner.is_empty() {
                return Value::Array(data.items.iter().cloned().map(Value::Object).collect());
            }
            return data.value_at(inner);
        }
        match path {
            "project" => return Value::String(self.project.to_owned()),
            "now" => return Value::from(self.now),
            "width" => return Value::from(self.width),
            "hidden" => return Value::from(self.hidden),
            "filter" => return Value::String(self.filter.to_owned()),
            "keys" => return Value::String(self.keys.to_owned()),
            _ => {}
        }
        if let Some(row) = self.row
            && let Some(value) = lookup_record(row, path.strip_prefix("row.").unwrap_or(path))
        {
            return value.into_owned();
        }
        let Some(data) = self.panel else {
            return Value::Null;
        };
        match path {
            "fetched_at" => data.fetched_at.map_or(Value::Null, Value::from),
            "stale" => Value::Bool(data.stale),
            "refreshing" => Value::Bool(data.refreshing),
            "count" => Value::from(data.items.len()),
            "error" => data.error.clone().map_or(Value::Null, Value::String),
            _ => path
                .strip_prefix("meta.")
                .and_then(|p| lookup_record(&data.meta, p))
                .map_or(Value::Null, Cow::into_owned),
        }
    }

    fn now(&self) -> u64 {
        self.now
    }
}
