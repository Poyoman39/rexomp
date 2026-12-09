//! The merged config tree: values with the layer each one comes from.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// A config layer, in merge order (§12.3); later layers win.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Layer {
    Defaults,
    Repo(PathBuf),
    Global(PathBuf),
    /// A `[projects."<key>"]` table of the global file.
    GlobalProject {
        file: PathBuf,
        key: String,
    },
    ProjectDir(PathBuf),
    /// One `REXOMP_<SECTION>__<KEY>` variable.
    Env(String),
}

impl Layer {
    pub fn file(&self) -> Option<&Path> {
        match self {
            Layer::Repo(file)
            | Layer::Global(file)
            | Layer::GlobalProject { file, .. }
            | Layer::ProjectDir(file) => Some(file),
            Layer::Defaults | Layer::Env(_) => None,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Layer::Defaults => "defaults",
            Layer::Repo(_) => "repo",
            Layer::Global(_) => "global",
            Layer::GlobalProject { .. } => "global project table",
            Layer::ProjectDir(_) => "project",
            Layer::Env(_) => "env",
        }
    }
}

/// Where a value was set: its layer and, for files, its 1-based line and column.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub layer: Layer,
    pub at: Option<(usize, usize)>,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.layer, self.layer.file(), self.at) {
            (Layer::Defaults, ..) => f.write_str("default"),
            (Layer::Env(var), ..) => write!(f, "env {var}"),
            (_, Some(file), Some((line, col))) => write!(f, "{}:{line}:{col}", file.display()),
            (layer, Some(file), None) => write!(f, "{} ({})", file.display(), layer.label()),
            (layer, None, _) => f.write_str(layer.label()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    String(String),
    Integer(i64),
    Float(f64),
    Boolean(bool),
    Datetime(String),
    Array(Vec<Value>),
    Table(Tree),
}

impl Value {
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::Value as Json;
        match self {
            Value::String(s) | Value::Datetime(s) => Json::String(s.clone()),
            Value::Integer(n) => Json::from(*n),
            Value::Float(f) => Json::from(*f),
            Value::Boolean(b) => Json::Bool(*b),
            Value::Array(items) => Json::Array(items.iter().map(Value::to_json).collect()),
            Value::Table(tree) => Json::Object(
                tree.iter()
                    .map(|(k, node)| (k.clone(), node.value.to_json()))
                    .collect(),
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub value: Value,
    pub origin: Origin,
}

pub type Tree = BTreeMap<String, Node>;

/// Deep merge: tables merge key by key, scalars and arrays replace (§12.3).
pub(crate) fn merge(base: &mut Tree, over: Tree) {
    for (key, node) in over {
        match (base.get_mut(&key), node) {
            (
                Some(Node {
                    value: Value::Table(base_table),
                    ..
                }),
                Node {
                    value: Value::Table(over_table),
                    ..
                },
            ) => merge(base_table, over_table),
            (_, node) => {
                base.insert(key, node);
            }
        }
    }
}

/// The node at a dotted path, if every segment exists.
pub fn get<'a>(tree: &'a Tree, path: &[&str]) -> Option<&'a Node> {
    let (last, parents) = path.split_last()?;
    let mut table = tree;
    for segment in parents {
        match &table.get(*segment)?.value {
            Value::Table(child) => table = child,
            _ => return None,
        }
    }
    table.get(*last)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(value: Value, layer: Layer) -> Node {
        Node {
            value,
            origin: Origin { layer, at: None },
        }
    }

    fn table(entries: Vec<(&str, Node)>, layer: Layer) -> Node {
        leaf(
            Value::Table(
                entries
                    .into_iter()
                    .map(|(k, v)| (k.to_owned(), v))
                    .collect(),
            ),
            layer,
        )
    }

    #[test]
    fn tables_merge_while_scalars_and_arrays_replace() {
        let low = Layer::Defaults;
        let high = Layer::Env("X".into());
        let mut base: Tree = [(
            "user".to_owned(),
            table(
                vec![
                    ("name", leaf(Value::String("a".into()), low.clone())),
                    (
                        "language",
                        leaf(Value::String("English".into()), low.clone()),
                    ),
                    (
                        "list",
                        leaf(
                            Value::Array(vec![Value::Integer(1), Value::Integer(2)]),
                            low.clone(),
                        ),
                    ),
                ],
                low.clone(),
            ),
        )]
        .into();
        let over: Tree = [(
            "user".to_owned(),
            table(
                vec![
                    ("name", leaf(Value::String("b".into()), high.clone())),
                    (
                        "list",
                        leaf(Value::Array(vec![Value::Integer(3)]), high.clone()),
                    ),
                ],
                high.clone(),
            ),
        )]
        .into();
        merge(&mut base, over);
        let name = get(&base, &["user", "name"]).unwrap();
        assert_eq!(name.value, Value::String("b".into()));
        assert_eq!(name.origin.layer, high);
        assert_eq!(get(&base, &["user", "language"]).unwrap().origin.layer, low);
        assert_eq!(
            get(&base, &["user", "list"]).unwrap().value,
            Value::Array(vec![Value::Integer(3)])
        );
    }
}
