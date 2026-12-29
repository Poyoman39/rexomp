//! `[subagents]`: agents of any harness that a rexomp agent can hand work to, one table per name.

use std::collections::BTreeMap;

use crate::roles::{self, SETTINGS_ROLES};
use crate::schema::{Diagnostic, Severity};
use crate::tree::{Node, Tree, Value, get};

/// The policy of each settings role, beside `subagents.use`.
pub(crate) const USE_BY_ROLE: &str = "use_by_role";

/// The settings of `[subagents]`, and the verbs of `rexomp sub`.
const RESERVED: [&str; 10] = [
    "use",
    USE_BY_ROLE,
    "send",
    "show",
    "hide",
    "open",
    "stop",
    "ls",
    "wait",
    "help",
];

/// `subagents.use`: when an agent hands work to its subagents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SubagentUse {
    #[default]
    Prefer,
    Only,
    Ask,
    Off,
    /// The harness's own subagents do the work; these only when named.
    Native,
}

impl SubagentUse {
    fn parse(name: &str) -> Option<SubagentUse> {
        Some(match name {
            "prefer" => SubagentUse::Prefer,
            "only" => SubagentUse::Only,
            "ask" => SubagentUse::Ask,
            "off" => SubagentUse::Off,
            "native" => SubagentUse::Native,
            _ => return None,
        })
    }

    fn read(table: &Tree, key: &str) -> Option<SubagentUse> {
        text(table, key).and_then(|name| Self::parse(&name))
    }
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
    /// The settings roles that see it and may start it; `None` for every role.
    pub roles: Option<Vec<String>>,
    /// Never started on an agent's own initiative.
    pub explicit: bool,
}

impl SubagentDef {
    /// Exact: `rexomp_tab` does not include `child_tab`.
    pub fn allows(&self, role: &str) -> bool {
        self.roles
            .as_ref()
            .is_none_or(|roles| roles.iter().any(|allowed| allowed == role))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Subagents {
    pub usage: SubagentUse,
    /// The policies set for one settings role; [`Subagents::usage_for`] applies the fallback.
    pub by_role: BTreeMap<String, SubagentUse>,
    /// The complete definitions, disabled ones included.
    pub defs: BTreeMap<String, SubagentDef>,
}

impl Subagents {
    /// The policy of a settings role.
    pub fn usage_for(&self, role: &str) -> SubagentUse {
        roles::chain(role)
            .find_map(|role| self.by_role.get(role).copied())
            .unwrap_or(self.usage)
    }

    /// The definitions a settings role may use, by name; none when its policy is `off`.
    pub fn visible(&self, role: &str) -> impl Iterator<Item = (&str, &SubagentDef)> {
        let on = self.usage_for(role) != SubagentUse::Off;
        self.defs
            .iter()
            .filter(move |(_, def)| on && def.enabled && def.allows(role))
            .map(|(name, def)| (name.as_str(), def))
    }

    /// The definitions at least one settings role may use, by name.
    pub fn enabled(&self) -> impl Iterator<Item = (&str, &SubagentDef)> {
        let on = SETTINGS_ROLES.map(|role| self.usage_for(role) != SubagentUse::Off);
        self.defs
            .iter()
            .filter(move |(_, def)| {
                def.enabled
                    && SETTINGS_ROLES
                        .iter()
                        .zip(on)
                        .any(|(role, on)| on && def.allows(role))
            })
            .map(|(name, def)| (name.as_str(), def))
    }

    pub(crate) fn from_tree(tree: &Tree) -> Subagents {
        let usage = match tree.get("subagents").map(|node| &node.value) {
            Some(Value::Table(table)) => SubagentUse::read(table, "use").unwrap_or_default(),
            _ => SubagentUse::default(),
        };
        let by_role = match get(tree, &["subagents", USE_BY_ROLE]).map(|node| &node.value) {
            Some(Value::Table(table)) => table
                .keys()
                .filter_map(|role| Some((role.clone(), SubagentUse::read(table, role)?)))
                .collect(),
            _ => BTreeMap::new(),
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
                        roles: texts(table, "roles"),
                        explicit: matches!(
                            table.get("explicit").map(|node| &node.value),
                            Some(Value::Boolean(true))
                        ),
                    },
                ))
            })
            .collect();
        Subagents {
            usage,
            by_role,
            defs,
        }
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
        .filter(|(name, _)| *name != USE_BY_ROLE)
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

fn texts(table: &Tree, field: &str) -> Option<Vec<String>> {
    match table.get(field).map(|node| &node.value) {
        Some(Value::Array(items)) => Some(
            items
                .iter()
                .filter_map(|item| match item {
                    Value::String(text) => Some(text.clone()),
                    _ => None,
                })
                .collect(),
        ),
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
