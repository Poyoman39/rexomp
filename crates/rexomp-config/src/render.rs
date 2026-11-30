//! The merged tree as TOML, optionally with each value's origin as a trailing comment.

use std::fmt::Write;

use crate::tree::{Node, Tree, Value};

/// Values under keys that look secret are replaced, so the output is safe to paste.
const SECRET_HINTS: &[&str] = &["token", "secret", "password", "key"];

pub fn render(tree: &Tree, origins: bool) -> String {
    let mut out = String::new();
    section(&mut out, tree, &mut Vec::new(), origins);
    out
}

fn section(out: &mut String, table: &Tree, path: &mut Vec<String>, origins: bool) {
    let (tables, values): (Vec<_>, Vec<_>) = table
        .iter()
        .partition(|(_, node)| matches!(node.value, Value::Table(_)));
    if !values.is_empty() && !path.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        let _ = writeln!(out, "[{}]", path.join("."));
    }
    for (key, node) in values {
        let value = if is_secret(key) {
            "\"<redacted>\"".to_owned()
        } else {
            inline(&node.value)
        };
        let _ = write!(out, "{} = {value}", bare_or_quoted(key));
        if origins {
            let _ = write!(out, "  # {}", node.origin);
        }
        out.push('\n');
    }
    for (key, node) in tables {
        if let Node {
            value: Value::Table(child),
            ..
        } = node
        {
            path.push(bare_or_quoted(key));
            section(out, child, path, origins);
            path.pop();
        }
    }
}

fn is_secret(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    SECRET_HINTS.iter().any(|hint| key.contains(hint))
}

fn inline(value: &Value) -> String {
    match value {
        Value::String(text) => toml::Value::String(text.clone()).to_string(),
        Value::Integer(number) => number.to_string(),
        Value::Float(number) => toml::Value::Float(*number).to_string(),
        Value::Boolean(flag) => flag.to_string(),
        Value::Datetime(datetime) => datetime.clone(),
        Value::Array(items) => {
            let items: Vec<_> = items.iter().map(inline).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Table(table) => {
            let entries: Vec<_> = table
                .iter()
                .map(|(key, node)| {
                    let value = if is_secret(key) {
                        "\"<redacted>\"".to_owned()
                    } else {
                        inline(&node.value)
                    };
                    format!("{} = {value}", bare_or_quoted(key))
                })
                .collect();
            format!("{{ {} }}", entries.join(", "))
        }
    }
}

fn bare_or_quoted(key: &str) -> String {
    let bare = !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        key.to_owned()
    } else {
        toml::Value::String(key.to_owned()).to_string()
    }
}
