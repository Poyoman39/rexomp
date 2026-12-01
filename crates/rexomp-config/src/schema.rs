//! Known keys and their types; validation turns a parsed TOML layer into a [`Tree`] of valid values.

use std::borrow::Cow;
use std::fmt;

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use crate::tree::{Layer, Node, Origin, Tree, Value};

pub(crate) enum Kind {
    Str,
    Bool,
    Int {
        min: i64,
        max: i64,
    },
    Enum(&'static [&'static str]),
    StrList,
    Table(Fields),
    /// An array of tables with these fields (`[[worktree.tasks.list]]`).
    TableList(Fields),
    /// `plugins`: the `enabled` list, then one free-form table per plugin, owned by that plugin.
    Plugins,
}

type Fields = &'static [(&'static str, Kind, &'static str)];

const RC1: &str = "1.0.0-rc.1";

const TIMEOUT: Kind = Kind::Int {
    min: 1,
    max: 600_000,
};

pub(crate) const ROOT: Fields = &[
    (
        "user",
        Kind::Table(&[("name", Kind::Str, RC1), ("language", Kind::Str, RC1)]),
        RC1,
    ),
    (
        "models",
        Kind::Table(&[
            ("master", Kind::Str, RC1),
            ("worker", Kind::Str, RC1),
            ("ask", Kind::Str, RC1),
            ("setup", Kind::Str, RC1),
            ("dashboard", Kind::Str, RC1),
        ]),
        RC1,
    ),
    (
        "spawn",
        Kind::Table(&[("branch_template", Kind::Str, RC1)]),
        RC1,
    ),
    // Shared with rexomp 0.x, same meaning: the personas plugin's name of a persona.
    ("persona", Kind::Table(&[("name", Kind::Str, RC1)]), RC1),
    (
        "worker",
        Kind::Table(&[("respawn_note", Kind::Enum(&["silent", "message"]), RC1)]),
        RC1,
    ),
    (
        "inbox",
        Kind::Table(&[("on_open", Kind::Enum(&["hold", "deliver"]), RC1)]),
        RC1,
    ),
    (
        "worktree",
        Kind::Table(&[
            ("location", Kind::Enum(&["auto", "sibling", "zed"]), RC1),
            ("dir", Kind::Str, RC1),
            (
                "tasks",
                Kind::Table(&[
                    ("zed_tasks", Kind::Str, RC1),
                    ("pinned", Kind::StrList, RC1),
                    (
                        "list",
                        Kind::TableList(&[
                            ("label", Kind::Str, RC1),
                            ("command", Kind::Str, RC1),
                            ("args", Kind::StrList, RC1),
                            ("cwd", Kind::Str, RC1),
                        ]),
                        RC1,
                    ),
                ]),
                RC1,
            ),
        ]),
        RC1,
    ),
    (
        "editor",
        Kind::Table(&[("command", Kind::Str, RC1), ("name", Kind::Str, RC1)]),
        RC1,
    ),
    (
        "timeouts",
        Kind::Table(&[
            ("rex_ms", TIMEOUT, RC1),
            ("git_ms", TIMEOUT, RC1),
            ("git_worktree_ms", TIMEOUT, RC1),
            ("fetch_interactive_ms", TIMEOUT, RC1),
            ("fetch_background_ms", TIMEOUT, RC1),
            ("gh_ms", TIMEOUT, RC1),
            ("omp_config_ms", TIMEOUT, RC1),
            ("omp_usage_ms", TIMEOUT, RC1),
        ]),
        RC1,
    ),
    (
        "ui",
        Kind::Table(&[
            (
                "button_style",
                Kind::Enum(&["top-icon", "outline", "pill", "notch", "two-tone"]),
                RC1,
            ),
            ("icons", Kind::Bool, RC1),
            (
                "screensaver",
                Kind::Table(&[
                    ("enabled", Kind::Bool, RC1),
                    ("idle_minutes", Kind::Int { min: 1, max: 1440 }, RC1),
                ]),
                RC1,
            ),
            ("work_band", Kind::Bool, RC1),
        ]),
        RC1,
    ),
    ("plugins", Kind::Plugins, RC1),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInfo {
    pub path: String,
    pub since: &'static str,
    pub choice: Choice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Text,
    Bool,
    Enum(&'static [&'static str]),
    Other,
}

pub fn keys() -> Vec<KeyInfo> {
    collect_keys(ROOT, "")
}

fn collect_keys(fields: Fields, prefix: &str) -> Vec<KeyInfo> {
    fields
        .iter()
        .flat_map(|(name, kind, since)| match kind {
            Kind::Table(nested) => collect_keys(nested, &join(prefix, name)),
            _ => vec![KeyInfo {
                path: join(prefix, name),
                since,
                choice: to_choice(kind),
            }],
        })
        .collect()
}

fn to_choice(kind: &Kind) -> Choice {
    match kind {
        Kind::Str => Choice::Text,
        Kind::Bool => Choice::Bool,
        Kind::Enum(values) => Choice::Enum(values),
        _ => Choice::Other,
    }
}

/// Settings of rexomp 0.x that share its config file; rexomp ignores them without a warning.
const LEGACY: &[&str] = &[
    "notion",
    "assistant",
    "screensaver",
    "work",
    "preview",
    "worktree.init",
    "worktree.init_pane_percent",
    "ui.main_tab_prefix",
];

/// The kind at a dotted path, for env values (`plugins.<name>.*` is free-form, so unknown).
pub(crate) fn kind_at(path: &[String]) -> Option<&'static Kind> {
    let (first, rest) = path.split_first()?;
    let mut kind = field(ROOT, first)?;
    for segment in rest {
        kind = match kind {
            Kind::Table(fields) => field(fields, segment)?,
            Kind::Plugins if segment == "enabled" => &Kind::StrList,
            _ => return None,
        };
    }
    Some(kind)
}

fn field(fields: Fields, name: &str) -> Option<&'static Kind> {
    fields
        .iter()
        .find(|(key, _, _)| *key == name)
        .map(|(_, kind, _)| kind)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// A rexomp 0.x setting, ignored.
    Note,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub origin: Option<Origin>,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let severity = match self.severity {
            Severity::Note => "note",
            Severity::Warning => "warning",
            Severity::Error => "error",
        };
        match &self.origin {
            Some(origin) => write!(f, "{origin}: {severity}: {}", self.message),
            None => write!(f, "{severity}: {}", self.message),
        }
    }
}

/// One layer being validated: its text locates spans, and diagnostics accumulate.
pub(crate) struct Check<'a> {
    pub layer: Layer,
    pub text: &'a str,
    pub diagnostics: &'a mut Vec<Diagnostic>,
}

impl Check<'_> {
    pub fn origin(&self, offset: Option<usize>) -> Origin {
        Origin {
            layer: self.layer.clone(),
            at: offset.map(|offset| line_col(self.text, offset)),
        }
    }

    pub fn report(&mut self, severity: Severity, offset: Option<usize>, message: String) {
        let origin = Some(self.origin(offset));
        self.diagnostics.push(Diagnostic {
            severity,
            origin,
            message,
        });
    }

    fn offset<T>(&self, spanned: &Spanned<T>) -> Option<usize> {
        (!self.text.is_empty()).then(|| spanned.span().start)
    }

    /// Validates a table against `fields`; unknown keys warn, invalid values are dropped with an error.
    /// `projects` at the root is left to the caller.
    pub fn table(&mut self, table: &DeTable<'_>, fields: Fields, path: &str) -> Tree {
        let mut tree = Tree::new();
        for (key, value) in in_file_order(table) {
            let name = key.get_ref().as_ref();
            if path.is_empty() && name == "projects" {
                continue;
            }
            let full = join(path, name);
            let at = self.offset(key);
            match fields.iter().find(|(field, _, _)| *field == name) {
                Some((_, kind, _)) => {
                    if let Some(node) = self.value(value, kind, &full) {
                        tree.insert(name.to_owned(), node);
                    }
                }
                None if LEGACY.contains(&full.as_str()) => self.report(
                    Severity::Note,
                    at,
                    format!("`{full}` is a rexomp 0.x setting, ignored"),
                ),
                None => self.report(
                    Severity::Warning,
                    at,
                    format!("unknown key `{full}`, ignored"),
                ),
            }
        }
        tree
    }

    pub fn value(&mut self, value: &Spanned<DeValue<'_>>, kind: &Kind, path: &str) -> Option<Node> {
        let at = self.offset(value);
        let checked = match (kind, value.get_ref()) {
            (Kind::Str, DeValue::String(text)) => Ok(Value::String(text.to_string())),
            (Kind::Bool, DeValue::Boolean(flag)) => Ok(Value::Boolean(*flag)),
            (Kind::Int { min, max }, DeValue::Integer(number)) => {
                match i64::from_str_radix(number.as_str(), number.radix()) {
                    Ok(number) if (*min..=*max).contains(&number) => Ok(Value::Integer(number)),
                    _ => Err(format!("expected an integer from {min} to {max}")),
                }
            }
            (Kind::Enum(allowed), DeValue::String(text)) if allowed.contains(&text.as_ref()) => {
                Ok(Value::String(text.to_string()))
            }
            (Kind::Enum(allowed), _) => Err(format!("expected one of {}", allowed.join(", "))),
            (Kind::StrList, DeValue::Array(items)) => items
                .iter()
                .map(|item| match item.get_ref() {
                    DeValue::String(text) => Ok(Value::String(text.to_string())),
                    _ => Err("expected an array of strings".to_owned()),
                })
                .collect::<Result<_, _>>()
                .map(Value::Array),
            (Kind::Table(fields), DeValue::Table(table)) => {
                Ok(Value::Table(self.table(table, fields, path)))
            }
            (Kind::Plugins, DeValue::Table(table)) => Ok(Value::Table(self.plugins(table))),
            (Kind::TableList(fields), DeValue::Array(items)) => items
                .iter()
                .map(|item| match item.get_ref() {
                    DeValue::Table(table) => Ok(Value::Table(self.table(table, fields, path))),
                    _ => Err("expected an array of tables".to_owned()),
                })
                .collect::<Result<_, _>>()
                .map(Value::Array),
            (Kind::TableList(_), _) => Err("expected an array of tables".to_owned()),
            (Kind::Str, _) => Err("expected a string".to_owned()),
            (Kind::Bool, _) => Err("expected a boolean".to_owned()),
            (Kind::Int { .. }, _) => Err("expected an integer".to_owned()),
            (Kind::StrList, _) => Err("expected an array of strings".to_owned()),
            (Kind::Table(_) | Kind::Plugins, _) => Err("expected a table".to_owned()),
        };
        match checked {
            Ok(checked) => Some(Node {
                value: checked,
                origin: self.origin(at),
            }),
            Err(expected) => {
                let found = describe(value.get_ref());
                self.report(
                    Severity::Error,
                    at,
                    format!("`{path}`: {expected}, found {found}; value ignored"),
                );
                None
            }
        }
    }

    fn plugins(&mut self, table: &DeTable<'_>) -> Tree {
        let mut tree = Tree::new();
        for (key, value) in in_file_order(table) {
            let name = key.get_ref().as_ref();
            let at = self.offset(key);
            if name == "enabled" {
                if let Some(node) = self.value(value, &Kind::StrList, "plugins.enabled") {
                    tree.insert(name.to_owned(), node);
                }
                continue;
            }
            let path = join("plugins", name);
            let DeValue::Table(settings) = value.get_ref() else {
                self.report(
                    Severity::Error,
                    self.offset(value),
                    format!(
                        "`{path}`: expected a table, found {}; value ignored",
                        describe(value.get_ref())
                    ),
                );
                continue;
            };
            let mut plugin = Tree::new();
            for (key, value) in in_file_order(settings) {
                let setting = key.get_ref().as_ref();
                let value = self.opaque(value);
                plugin.insert(setting.to_owned(), value);
            }
            tree.insert(
                name.to_owned(),
                Node {
                    value: Value::Table(plugin),
                    origin: self.origin(at),
                },
            );
        }
        tree
    }

    /// A plugin's own setting, kept as is: the plugin validates it.
    fn opaque(&self, value: &Spanned<DeValue<'_>>) -> Node {
        Node {
            value: opaque_value(value.get_ref(), self),
            origin: self.origin(self.offset(value)),
        }
    }
}

fn opaque_value(value: &DeValue<'_>, check: &Check<'_>) -> Value {
    match value {
        DeValue::String(text) => Value::String(text.to_string()),
        DeValue::Integer(number) => i64::from_str_radix(number.as_str(), number.radix())
            .map(Value::Integer)
            .unwrap_or_else(|_| Value::String(number.to_string())),
        DeValue::Float(number) => number
            .as_str()
            .replace('_', "")
            .parse()
            .map(Value::Float)
            .unwrap_or_else(|_| Value::String(number.to_string())),
        DeValue::Boolean(flag) => Value::Boolean(*flag),
        DeValue::Datetime(datetime) => Value::Datetime(datetime.to_string()),
        DeValue::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| opaque_value(item.get_ref(), check))
                .collect(),
        ),
        DeValue::Table(table) => Value::Table(
            table
                .iter()
                .map(|(key, value)| (key.get_ref().to_string(), check.opaque(value)))
                .collect(),
        ),
    }
}

fn describe(value: &DeValue<'_>) -> Cow<'static, str> {
    match value {
        DeValue::String(text) => format!("{text:?}").into(),
        DeValue::Integer(number) => number.to_string().into(),
        DeValue::Float(number) => number.to_string().into(),
        DeValue::Boolean(flag) => flag.to_string().into(),
        other => other.type_str().into(),
    }
}

/// Entries sorted by position, so diagnostics and merges follow the file.
pub(crate) fn in_file_order<'t, 'i>(
    table: &'t DeTable<'i>,
) -> Vec<(&'t Spanned<Cow<'i, str>>, &'t Spanned<DeValue<'i>>)> {
    let mut entries: Vec<_> = table.iter().collect();
    entries.sort_by_key(|(key, _)| key.span().start);
    entries
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

/// 1-based line and column (in characters) of a byte offset.
fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let before = text.get(..offset).unwrap_or(text);
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |line| line.chars().count())
        + 1;
    (line, column)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_counts_lines_and_characters() {
        let text = "a = 1\nbé = 2\n";
        assert_eq!(line_col(text, 0), (1, 1));
        assert_eq!(line_col(text, 6), (2, 1));
        assert_eq!(line_col(text, text.find('=').unwrap()), (1, 3));
        assert_eq!(line_col(text, text.rfind('=').unwrap()), (2, 4));
    }

    #[test]
    fn kind_at_follows_tables_and_stops_at_plugin_settings() {
        let path = |p: &str| p.split('.').map(str::to_owned).collect::<Vec<_>>();
        assert!(matches!(kind_at(&path("user.name")), Some(Kind::Str)));
        assert!(matches!(
            kind_at(&path("timeouts.rex_ms")),
            Some(Kind::Int { .. })
        ));
        assert!(matches!(
            kind_at(&path("plugins.enabled")),
            Some(Kind::StrList)
        ));
        assert!(kind_at(&path("plugins.deploy.env")).is_none());
        assert!(kind_at(&path("user.nope")).is_none());
    }

    #[test]
    fn keys_lists_leaves_with_their_choice_and_version() {
        let all = keys();
        let entry = |path: &str| all.iter().find(|key| key.path == path).cloned();
        assert_eq!(
            entry("user.name"),
            Some(KeyInfo {
                path: "user.name".to_owned(),
                since: "1.0.0-rc.1",
                choice: Choice::Text,
            })
        );
        assert_eq!(
            entry("ui.icons").map(|key| (key.since, key.choice)),
            Some(("1.0.0-rc.1", Choice::Bool))
        );
        assert_eq!(
            entry("worktree.location").map(|key| (key.since, key.choice)),
            Some(("1.0.0-rc.1", Choice::Enum(&["auto", "sibling", "zed"])))
        );
        assert_eq!(entry("plugins").map(|key| key.choice), Some(Choice::Other));
        assert!(entry("ui.screensaver.enabled").is_some());
        assert!(entry("ui.screensaver").is_none());
    }
}
