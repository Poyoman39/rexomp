//! `[subagents]`: agents of any harness that a rexomp agent can hand work to, one table per name.

use std::collections::BTreeMap;

use crate::schema::{Diagnostic, Severity};
use crate::tree::{Node, Tree, Value, get};

/// `use`, and the verbs of `rexomp sub`.
const RESERVED: [&str; 9] = [
    "use", "send", "show", "hide", "open", "stop", "ls", "wait", "help",
];

/// `subagents.use`: when an agent hands work to its subagents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SubagentUse {
    #[default]
    Prefer,
    Only,
    Ask,
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubagentDef {
    pub description: String,
    pub agent: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// False for a read-only subagent.
    pub write: bool,
    pub prompt: Option<String>,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Subagents {
    pub usage: SubagentUse,
    /// The complete definitions, disabled ones included.
    pub defs: BTreeMap<String, SubagentDef>,
}

impl Subagents {
    /// The usable definitions by name; none when `use` is `off`.
    pub fn enabled(&self) -> impl Iterator<Item = (&str, &SubagentDef)> {
        self.defs
            .iter()
            .filter(|(_, def)| self.usage != SubagentUse::Off && def.enabled)
            .map(|(name, def)| (name.as_str(), def))
    }

    pub(crate) fn from_tree(tree: &Tree) -> Subagents {
        let usage = match get(tree, &["subagents", "use"]).map(|node| &node.value) {
            Some(Value::String(usage)) => match usage.as_str() {
                "only" => SubagentUse::Only,
                "ask" => SubagentUse::Ask,
                "off" => SubagentUse::Off,
                _ => SubagentUse::Prefer,
            },
            _ => SubagentUse::Prefer,
        };
        let defs = tables(tree)
            .filter_map(|(name, _, table)| {
                Some((
                    name.to_owned(),
                    SubagentDef {
                        description: text(table, "description")?,
                        agent: text(table, "agent")?,
                        model: text(table, "model"),
                        effort: text(table, "effort"),
                        write: flag(table, "write"),
                        prompt: text(table, "prompt"),
                        enabled: flag(table, "enabled"),
                    },
                ))
            })
            .collect();
        Subagents { usage, defs }
    }

    /// Reports what a definition lacks once every layer is merged, since one layer may complete
    /// another. A disabled one may stay incomplete.
    pub(crate) fn report_incomplete(tree: &Tree, diagnostics: &mut Vec<Diagnostic>) {
        for (name, node, table) in tables(tree).filter(|(_, _, table)| flag(table, "enabled")) {
            let missing: Vec<&str> = ["description", "agent"]
                .into_iter()
                .filter(|field| text(table, field).is_none())
                .collect();
            if missing.is_empty() {
                continue;
            }
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                origin: Some(node.origin.clone()),
                message: format!(
                    "`subagents.{name}`: {} missing, subagent ignored; create one in one go with `rexomp config add subagents.{name} --json '{{\"description\":\"…\",\"agent\":\"omp\"}}'`",
                    missing
                        .iter()
                        .map(|field| format!("`{field}`"))
                        .collect::<Vec<_>>()
                        .join(" and "),
                ),
            });
        }
    }

    pub(crate) fn check_name(name: &str) -> Result<(), String> {
        if RESERVED.contains(&name) {
            return Err(format!(
                "this name is reserved ({}); pick another one",
                RESERVED.join(", ")
            ));
        }
        let valid = name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
        if valid {
            Ok(())
        } else {
            Err(
                "invalid name; use lowercase letters, digits, `-` and `_`, starting with a letter or a digit"
                    .to_owned(),
            )
        }
    }
}

fn tables(tree: &Tree) -> impl Iterator<Item = (&str, &Node, &Tree)> {
    let subagents = match tree.get("subagents").map(|node| &node.value) {
        Some(Value::Table(subagents)) => Some(subagents),
        _ => None,
    };
    subagents
        .into_iter()
        .flatten()
        .filter_map(|(name, node)| match &node.value {
            Value::Table(table) => Some((name.as_str(), node, table)),
            _ => None,
        })
}

/// A blank text counts as unset.
fn text(table: &Tree, field: &str) -> Option<String> {
    match table.get(field).map(|node| &node.value) {
        Some(Value::String(text)) if !text.trim().is_empty() => Some(text.clone()),
        _ => None,
    }
}

/// `write` and `enabled` default to true.
fn flag(table: &Tree, field: &str) -> bool {
    !matches!(
        table.get(field).map(|node| &node.value),
        Some(Value::Boolean(false))
    )
}
