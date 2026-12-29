//! The merged tree as TOML, optionally with each value's origin as a trailing comment.

use std::fmt::Write;
use std::iter;

use crate::load;
use crate::schema::{Fields, Kind, ROOT, SUBAGENT};
use crate::tree::{self, Node, Tree, Value};
use crate::version;

/// Values under keys that look secret are replaced, so the output is safe to paste.
const SECRET_HINTS: &[&str] = &["token", "secret", "password", "key"];

pub fn render(tree: &Tree, origins: bool, notes: &[(&str, &str)]) -> String {
    let mut out = String::new();
    section(&mut out, tree, &mut Vec::new(), origins, notes);
    out
}

pub fn render_defaults() -> String {
    let tree = load::defaults(&mut Vec::new());
    let header = format!("v = {}\n\n", toml::Value::String(version::current()));
    build_sections(&[], header, ROOT, &tree).join("\n")
}

fn build_sections(path: &[&str], header: String, fields: Fields, tree: &Tree) -> Vec<String> {
    let leaves: String = fields
        .iter()
        .filter(|(_, kind, _, _, _)| kind.section().is_none())
        .map(|(name, _, _, _, description)| build_leaf(path, name, description, tree))
        .collect();
    let nested = fields.iter().flat_map(|(name, kind, _, _, description)| {
        let child: Vec<&str> = path.iter().copied().chain(iter::once(*name)).collect();
        let mut sections = kind.section().map_or_else(Vec::new, |fields| {
            build_sections(
                &child,
                format!("# {description}\n[{}]\n", child.join(".")),
                fields,
                tree,
            )
        });
        if matches!(kind, Kind::Subagents) {
            let fields: String = SUBAGENT
                .iter()
                .map(|(name, _, _, _, description)| format!("# {description}\n# {name} =\n"))
                .collect();
            sections.push(format!("# [subagents.<name>]\n{fields}"));
        }
        sections
    });
    iter::once(header + &leaves).chain(nested).collect()
}

fn build_leaf(path: &[&str], name: &str, description: &str, tree: &Tree) -> String {
    let full: Vec<&str> = path.iter().copied().chain(iter::once(name)).collect();
    let line = tree::get(tree, &full).map_or_else(
        || format!("# {name} ="),
        |node| format!("{name} = {}", inline(&node.value)),
    );
    format!("# {description}\n{line}\n")
}

fn section(
    out: &mut String,
    table: &Tree,
    path: &mut Vec<String>,
    origins: bool,
    notes: &[(&str, &str)],
) {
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
        let dotted = path
            .iter()
            .map(String::as_str)
            .chain(iter::once(key.as_str()))
            .collect::<Vec<_>>()
            .join(".");
        notes
            .iter()
            .filter(|(note_path, _)| *note_path == dotted)
            .for_each(|(_, note)| {
                let _ = write!(out, "  # {note}");
            });
        out.push('\n');
    }
    for (key, node) in tables {
        if let Node {
            value: Value::Table(child),
            ..
        } = node
        {
            path.push(bare_or_quoted(key));
            section(out, child, path, origins, notes);
            path.pop();
        }
    }
}

pub(crate) fn is_secret(key: &str) -> bool {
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
