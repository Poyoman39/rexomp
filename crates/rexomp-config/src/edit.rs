//! `config set|unset|add|remove|undo` (§19): edits one config file in place with `toml_edit`, so comments,
//! formatting and rexomp 0.x tables survive. A change is validated with the loader's own rules
//! before anything is written, and the previous version is kept for undo.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value as Json;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, Value as TomlValue};

use crate::history::Versioned;
use crate::load::{Files, RealFiles, Sources, build};
use crate::migrate;
use crate::roles;
use crate::schema::{self, Kind, Severity};
use crate::subagents::USE_BY_ROLE;

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error("unknown key `{0}` (see `rexomp config show` for the keys)")]
    UnknownKey(String),
    #[error("`{key}`: {reason}")]
    BadValue { key: String, reason: String },
    #[error("{} does not parse, so it was not changed: {reason}", file.display())]
    Unparsable { file: PathBuf, reason: String },
    #[error("refused, nothing written:\n{}", .0.join("\n"))]
    Invalid(Vec<String>),
    #[error("`{0}` is not set in this file")]
    NotSet(String),
    #[error("`{key}`: {reason}")]
    NoMatch { key: String, reason: String },
    #[error("nothing to undo")]
    NothingToUndo,
    #[error("{}: {source}", file.display())]
    Io { file: PathBuf, source: io::Error },
}

/// Which file a change goes to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    /// `~/.config/rexomp/config.toml`, shared with rexomp 0.x.
    Global,
    /// `~/.config/rexomp/projects/<project>/config.toml`.
    Project,
}

pub struct ConfigEdit<'a> {
    sources: &'a Sources,
    file: Versioned,
}

impl<'a> ConfigEdit<'a> {
    /// `None` for [`Scope::Project`] outside a project.
    pub fn new(sources: &'a Sources, scope: Scope) -> Option<ConfigEdit<'a>> {
        let file = match scope {
            Scope::Global => sources.global_file(),
            Scope::Project => sources.project_dir()?.join("config.toml"),
        };
        Some(ConfigEdit {
            sources,
            file: Versioned::new(file),
        })
    }

    pub fn file(&self) -> &Path {
        self.file.file()
    }

    fn io(&self, source: io::Error) -> EditError {
        EditError::Io {
            file: self.file.file().to_path_buf(),
            source,
        }
    }

    fn document(&self) -> Result<DocumentMut, EditError> {
        let text = self
            .file
            .read()
            .map_err(|e| self.io(e))?
            .unwrap_or_default();
        let text = migrate::upgrade(&text).unwrap_or(text);
        text.parse::<DocumentMut>()
            .map_err(|e| EditError::Unparsable {
                file: self.file.file().to_path_buf(),
                reason: e.message().to_owned(),
            })
    }

    /// Sets `key` (dotted) to `raw`, typed by the schema. Returns the new file text.
    pub fn set(&self, key: &str, raw: &str) -> Result<String, EditError> {
        let path: Vec<&str> = key.split('.').collect();
        let value = Self::value(key, &path, raw)?;
        let mut doc = self.document()?;
        let (last, table) = self.parent(&mut doc, key, &path)?;
        match table.get_mut(last).and_then(Item::as_value_mut) {
            // Keeps the comment and spacing around an existing value.
            Some(existing) => {
                let decor = existing.decor().clone();
                *existing = value;
                *existing.decor_mut() = decor;
            }
            None => {
                table.insert(last, Item::Value(value));
            }
        }
        self.commit(doc.to_string())
    }

    /// Appends one entry, a JSON object checked against the schema, to the list of tables `key`,
    /// or creates the subagent `subagents.<name>`.
    pub fn add(&self, key: &str, json: &str) -> Result<String, EditError> {
        let path: Vec<&str> = key.split('.').collect();
        if let ["subagents", name] = path[..]
            && schema::is_subagent(name)
        {
            return self.add_subagent(key, &path, json);
        }
        let fields = Self::table_list(key, &path)?;
        let entry = Self::entry(key, fields, json)?;
        let mut doc = self.document()?;
        let (last, table) = self.parent(&mut doc, key, &path)?;
        match table.get_mut(last) {
            None => {
                let mut list = ArrayOfTables::new();
                list.push(entry);
                table.insert(last, Item::ArrayOfTables(list));
            }
            Some(Item::ArrayOfTables(list)) => list.push(entry),
            Some(Item::Value(TomlValue::Array(list))) => {
                list.push(TomlValue::InlineTable(entry.into_inline_table()));
            }
            Some(_) => {
                return Err(EditError::BadValue {
                    key: key.to_owned(),
                    reason: format!("is not a list of tables in {}", self.file.file().display()),
                });
            }
        }
        self.commit(doc.to_string())
    }

    fn add_subagent(&self, key: &str, path: &[&str], json: &str) -> Result<String, EditError> {
        let entry = Self::entry(key, schema::SUBAGENT, json)?;
        let mut doc = self.document()?;
        let (name, table) = self.parent(&mut doc, key, path)?;
        if table.contains_key(name) {
            return Err(EditError::BadValue {
                key: key.to_owned(),
                reason: format!(
                    "already in {}; change a field with `rexomp config set {key}.<field>`, or remove it first with `rexomp config unset {key}`",
                    self.file.file().display()
                ),
            });
        }
        table.insert(name, Item::Table(entry));
        self.commit(doc.to_string())
    }

    /// Removes the one entry of the list of tables `key` that `selector` picks.
    pub fn remove_entry(&self, key: &str, selector: &Selector) -> Result<String, EditError> {
        let path: Vec<&str> = key.split('.').collect();
        Self::table_list(key, &path)?;
        let mut doc = self.document()?;
        let (last, table) = self.parent(&mut doc, key, &path)?;
        let no_match = |reason: String| EditError::NoMatch {
            key: key.to_owned(),
            reason,
        };
        let empty = match table.get_mut(last) {
            Some(Item::ArrayOfTables(list)) => {
                let tables: Vec<&Table> = list.iter().collect();
                let index = selector
                    .pick(&tables, |t, f| t.get(f).and_then(Item::as_str))
                    .map_err(no_match)?;
                list.remove(index);
                list.is_empty()
            }
            Some(Item::Value(TomlValue::Array(list))) => {
                let tables: Vec<_> = list.iter().filter_map(TomlValue::as_inline_table).collect();
                let index = selector
                    .pick(&tables, |t, f| t.get(f).and_then(TomlValue::as_str))
                    .map_err(no_match)?;
                list.remove(index);
                list.is_empty()
            }
            _ => return Err(EditError::NotSet(key.to_owned())),
        };
        if empty {
            Self::remove(doc.as_table_mut(), &path);
        }
        self.commit(doc.to_string())
    }

    /// The table that holds the last segment of `path`, created as needed.
    fn parent<'d, 'p>(
        &self,
        doc: &'d mut DocumentMut,
        key: &str,
        path: &[&'p str],
    ) -> Result<(&'p str, &'d mut Table), EditError> {
        let (last, parents) = path
            .split_last()
            .ok_or_else(|| EditError::UnknownKey(key.to_owned()))?;
        let mut table: &mut Table = doc.as_table_mut();
        for segment in parents {
            let entry = table.entry(segment).or_insert_with(|| {
                let mut parent = Table::new();
                parent.set_implicit(true);
                Item::Table(parent)
            });
            table = entry.as_table_mut().ok_or_else(|| EditError::BadValue {
                key: key.to_owned(),
                reason: format!(
                    "`{segment}` is not a table in {}",
                    self.file.file().display()
                ),
            })?;
        }
        Ok((last, table))
    }

    fn table_list(key: &str, path: &[&str]) -> Result<schema::Fields, EditError> {
        let owned: Vec<String> = path.iter().map(|s| (*s).to_owned()).collect();
        match schema::kind_at(&owned) {
            Some(Kind::TableList(fields)) => Ok(fields),
            Some(_) => Err(EditError::BadValue {
                key: key.to_owned(),
                reason: "is not a list of tables; use `rexomp config set` or `rexomp config unset`"
                    .to_owned(),
            }),
            None => Err(EditError::UnknownKey(key.to_owned())),
        }
    }

    /// `json` as a table entry with only the fields the schema knows, each of its type.
    fn entry(key: &str, fields: schema::Fields, json: &str) -> Result<Table, EditError> {
        let bad = |reason: String| EditError::BadValue {
            key: key.to_owned(),
            reason,
        };
        let object = match serde_json::from_str::<Json>(json) {
            Ok(Json::Object(object)) if !object.is_empty() => object,
            _ => return Err(bad("expected a non-empty JSON object".to_owned())),
        };
        if let Some(name) = object
            .keys()
            .find(|name| !fields.iter().any(|(f, ..)| f == name))
        {
            let known: Vec<&str> = fields.iter().map(|(field, ..)| *field).collect();
            return Err(bad(format!(
                "unknown field `{name}` (expected {})",
                known.join(", ")
            )));
        }
        let mut table = Table::new();
        // In schema order, so every entry reads the same.
        for (name, kind, _, _, _) in fields {
            let Some(value) = object.get(*name) else {
                continue;
            };
            let value: TomlValue = match (kind, value) {
                (Kind::Str, Json::String(text)) => text.as_str().into(),
                (Kind::Bool, Json::Bool(flag)) => (*flag).into(),
                (Kind::Int { min, max }, Json::Number(n))
                    if n.as_i64().is_some_and(|n| (*min..=*max).contains(&n)) =>
                {
                    n.as_i64().unwrap_or_default().into()
                }
                (Kind::Enum(options), Json::String(text)) if options.contains(&text.as_str()) => {
                    text.as_str().into()
                }
                (Kind::Enum(options), _) => {
                    return Err(bad(format!(
                        "field `{name}`: expected one of {}",
                        options.join(", ")
                    )));
                }
                (Kind::StrList, Json::Array(items)) if items.iter().all(Json::is_string) => {
                    TomlValue::Array(items.iter().filter_map(Json::as_str).collect())
                }
                (Kind::Roles, Json::Array(items)) if items.iter().all(Json::is_string) => {
                    let names: Vec<&str> = items.iter().filter_map(Json::as_str).collect();
                    roles::check(&names).map_err(|reason| {
                        bad(format!("field `{name}`: {reason}, found {value}"))
                    })?;
                    TomlValue::Array(names.into_iter().collect())
                }
                _ => return Err(bad(format!("field `{name}` has the wrong type"))),
            };
            table.insert(name, Item::Value(value));
        }
        Ok(table)
    }

    pub fn unset(&self, key: &str) -> Result<String, EditError> {
        let path: Vec<&str> = key.split('.').collect();
        let mut doc = self.document()?;
        if !Self::remove(doc.as_table_mut(), &path) {
            return Err(EditError::NotSet(key.to_owned()));
        }
        self.commit(doc.to_string())
    }

    /// Removes `path`, then the tables it leaves empty.
    fn remove(table: &mut Table, path: &[&str]) -> bool {
        match path {
            [] => false,
            [last] => table.remove(last).is_some(),
            [first, rest @ ..] => {
                let Some(child) = table.get_mut(first).and_then(Item::as_table_mut) else {
                    return false;
                };
                let removed = Self::remove(child, rest);
                if removed && child.is_empty() {
                    table.remove(first);
                }
                removed
            }
        }
    }

    /// Validates the new text like `config check` does, then writes it, keeping the old version.
    fn commit(&self, text: String) -> Result<String, EditError> {
        let text = migrate::upgrade(&text).unwrap_or(text);
        let errors = Self::errors(self.sources, self.file.file(), &text);
        if !errors.is_empty() {
            return Err(EditError::Invalid(errors));
        }
        self.file.write(&text, false).map_err(|e| self.io(e))?;
        Ok(text)
    }

    /// The loader's errors for `file` if it held `text`.
    pub fn errors(sources: &Sources, file: &Path, text: &str) -> Vec<String> {
        let files = Pending { file, text };
        let loaded = build(sources, &files, &mut HashMap::new());
        loaded
            .diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .filter(|d| {
                d.origin
                    .as_ref()
                    .is_some_and(|o| o.layer.file() == Some(file))
            })
            .map(ToString::to_string)
            .collect()
    }

    /// The previous versions of the file, newest first.
    pub fn history(&self) -> Result<Vec<crate::history::Version>, EditError> {
        self.file.history().map_err(|e| self.io(e))
    }

    pub fn undo(&self) -> Result<crate::history::Version, EditError> {
        let version = self
            .file
            .undo()
            .map_err(|e| self.io(e))?
            .ok_or(EditError::NothingToUndo)?;
        if let Some(text) = self
            .file
            .read()
            .map_err(|e| self.io(e))?
            .as_deref()
            .and_then(migrate::upgrade)
        {
            self.file.replace(&text, false).map_err(|e| self.io(e))?;
        }
        Ok(version)
    }

    /// `raw` as the TOML value the schema expects at `path`.
    fn value(key: &str, path: &[&str], raw: &str) -> Result<TomlValue, EditError> {
        let owned: Vec<String> = path.iter().map(|s| (*s).to_owned()).collect();
        let bad = |reason: String| EditError::BadValue {
            key: key.to_owned(),
            reason,
        };
        let free_form = path.len() >= 3 && path[0] == "plugins";
        let parsed = || {
            format!("v = {raw}")
                .parse::<DocumentMut>()
                .ok()
                .and_then(|doc| doc.get("v").and_then(Item::as_value).cloned())
        };
        let list = || match parsed() {
            Some(TomlValue::Array(array)) if array.iter().all(TomlValue::is_str) => array,
            _ => raw
                .trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .split(',')
                .map(|s| s.trim().trim_matches('"'))
                .filter(|s| !s.is_empty())
                .collect(),
        };
        let kind = match schema::kind_at(&owned) {
            Some(kind) => kind,
            None if matches!(path, ["subagents", USE_BY_ROLE, _]) => {
                return Err(bad(roles::unknown()));
            }
            None if free_form => {
                return Ok(parsed().unwrap_or_else(|| raw.into()));
            }
            None => return Err(EditError::UnknownKey(key.to_owned())),
        };
        match kind {
            Kind::Str => Ok(raw.into()),
            Kind::Bool => match raw {
                "true" => Ok(true.into()),
                "false" => Ok(false.into()),
                _ => Err(bad("expected true or false".to_owned())),
            },
            Kind::Int { min, max } => match raw.parse::<i64>() {
                Ok(n) if (*min..=*max).contains(&n) => Ok(n.into()),
                _ => Err(bad(format!("expected an integer from {min} to {max}"))),
            },
            Kind::Enum(options) if options.contains(&raw) => Ok(raw.into()),
            Kind::Enum(options) => Err(bad(format!("expected one of {}", options.join(", ")))),
            Kind::StrList => Ok(TomlValue::Array(list())),
            Kind::Roles => {
                let list = list();
                let names: Vec<&str> = list.iter().filter_map(TomlValue::as_str).collect();
                roles::check(&names).map_err(|reason| bad(format!("{reason}, found {raw:?}")))?;
                Ok(TomlValue::Array(list))
            }
            Kind::Table(_) if path[0] == "subagents" && schema::is_subagent(path[1]) => Err(bad(
                "is a subagent; set one of its fields, or create it with `rexomp config add`"
                    .to_owned(),
            )),
            Kind::Table(_) | Kind::Plugins | Kind::Subagents => {
                Err(bad("is a table; set one of its keys".to_owned()))
            }
            Kind::TableList(_) => Err(bad(
                "is a list of tables; use `rexomp config add` or `rexomp config remove`".to_owned(),
            )),
        }
    }
}

/// The real files, with `file` replaced by the text about to be written.
struct Pending<'a> {
    file: &'a Path,
    text: &'a str,
}

impl Files for Pending<'_> {
    fn read(&self, path: &Path) -> io::Result<String> {
        if path == self.file {
            return Ok(self.text.to_owned());
        }
        RealFiles.read(path)
    }

    fn canonical(&self, path: &Path) -> PathBuf {
        RealFiles.canonical(path)
    }
}

/// Which entry of a list of tables `remove_entry` removes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Selector {
    /// 0 is the first entry.
    Index(usize),
    /// The one entry whose string field equals the value (`label=dev`).
    Field(String, String),
}

impl Selector {
    /// `field=value`.
    pub fn matching(text: &str) -> Option<Selector> {
        let (field, value) = text.split_once('=')?;
        Some(Selector::Field(
            field.trim().to_owned(),
            value.trim().to_owned(),
        ))
    }

    fn pick<'e, T>(
        &self,
        entries: &'e [T],
        field: impl Fn(&'e T, &str) -> Option<&'e str>,
    ) -> Result<usize, String> {
        match self {
            Selector::Index(index) if *index < entries.len() => Ok(*index),
            Selector::Index(index) => Err(format!("no entry {index} ({} entries)", entries.len())),
            Selector::Field(name, value) => {
                let hits: Vec<usize> = (0..entries.len())
                    .filter(|&i| field(&entries[i], name) == Some(value.as_str()))
                    .collect();
                match hits.as_slice() {
                    [index] => Ok(*index),
                    [] => Err(format!("no entry with {name} = {value:?}")),
                    _ => Err(format!(
                        "{} entries have {name} = {value:?}; use --index",
                        hits.len()
                    )),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{ConfigEdit, EditError, Scope, Selector};
    use crate::load::{Project, Sources};
    use crate::migrate::upgrade;
    use crate::version::current;

    fn sources(tmp: &std::path::Path) -> Sources {
        Sources {
            config_home: tmp.join("config"),
            home: None,
            project: Some(Project {
                root: tmp.join("demo"),
                name: "demo".to_owned(),
            }),
            env: Vec::new(),
        }
    }

    const GLOBAL: &str =
        "# my settings\n[user]\nname = \"J\" # me\n\n[notion]\ntoken_env = \"NOTION\"\n";

    #[test]
    fn set_keeps_comments_and_0x_tables_and_undo_restores() {
        let tmp = tempfile::tempdir().unwrap();
        let sources = sources(tmp.path());
        fs::create_dir_all(tmp.path().join("config/rexomp")).unwrap();
        fs::write(sources.global_file(), GLOBAL).unwrap();
        let edit = ConfigEdit::new(&sources, Scope::Global).unwrap();
        edit.set("user.name", "Jonas").unwrap();
        edit.set("user.language", "French").unwrap();
        edit.set("ui.screensaver.idle_minutes", "15").unwrap();
        let text = fs::read_to_string(sources.global_file()).unwrap();
        assert!(text.starts_with(&format!(
            "v = \"{}\"\n# my settings\n[user]\nname = \"Jonas\" # me\n",
            current()
        )));
        assert!(text.contains("language = \"French\""));
        assert!(text.contains("[notion]\ntoken_env = \"NOTION\""));
        assert!(text.contains("[ui.screensaver]\nidle_minutes = 15"));

        edit.unset("ui.screensaver.idle_minutes").unwrap();
        assert!(
            !fs::read_to_string(sources.global_file())
                .unwrap()
                .contains("[ui")
        );
        assert!(matches!(
            edit.unset("ui.screensaver.idle_minutes"),
            Err(EditError::NotSet(_))
        ));
        assert_eq!(edit.history().unwrap().len(), 4);
        for _ in 0..4 {
            edit.undo().unwrap();
        }
        assert_eq!(
            fs::read_to_string(sources.global_file()).ok(),
            upgrade(GLOBAL)
        );
        assert!(matches!(edit.undo(), Err(EditError::NothingToUndo)));
    }

    #[test]
    fn refuses_unknown_keys_bad_values_and_files_that_would_not_check() {
        let tmp = tempfile::tempdir().unwrap();
        let sources = sources(tmp.path());
        let edit = ConfigEdit::new(&sources, Scope::Project).unwrap();
        assert!(matches!(
            edit.set("user.nmae", "x"),
            Err(EditError::UnknownKey(_))
        ));
        assert!(matches!(
            edit.set("worktree.location", "far"),
            Err(EditError::BadValue { .. })
        ));
        assert!(matches!(
            edit.set("timeouts.gh_ms", "0"),
            Err(EditError::BadValue { .. })
        ));
        assert!(matches!(
            edit.set("user", "x"),
            Err(EditError::BadValue { .. })
        ));
        assert!(!edit.file().exists());
        edit.set("models.rexomp_tab", "sonnet").unwrap();
        assert!(edit.file().ends_with("projects/demo/config.toml"));
        edit.set("plugins.enabled", "scripts, zed").unwrap();
        assert!(
            fs::read_to_string(edit.file())
                .unwrap()
                .contains("enabled = [\"scripts\", \"zed\"]")
        );
        edit.set("plugins.enabled", r#"["a, b", "c"]"#).unwrap();
        assert!(
            fs::read_to_string(edit.file())
                .unwrap()
                .contains("enabled = [\"a, b\", \"c\"]")
        );

        // A file that already has an error stays as it is: the result would not pass check.
        let broken = "[ui]\nbutton_style = 3\n";
        fs::write(edit.file(), broken).unwrap();
        assert!(matches!(
            edit.set("user.name", "Jonas"),
            Err(EditError::Invalid(_))
        ));
        assert_eq!(fs::read_to_string(edit.file()).unwrap(), broken);
    }

    const TASKS: &str = "worktree.tasks.list";

    #[test]
    fn add_appends_checked_entries_and_remove_and_undo_take_them_back() {
        let tmp = tempfile::tempdir().unwrap();
        let sources = sources(tmp.path());
        fs::create_dir_all(tmp.path().join("config/rexomp")).unwrap();
        fs::write(sources.global_file(), GLOBAL).unwrap();
        let edit = ConfigEdit::new(&sources, Scope::Global).unwrap();
        edit.add(
            TASKS,
            r#"{"label":"dev","command":"bun","args":["run","dev"]}"#,
        )
        .unwrap();
        edit.add(
            TASKS,
            r#"{"label":"test","command":"bun","args":["test"],"cwd":"web"}"#,
        )
        .unwrap();
        let text = fs::read_to_string(sources.global_file()).unwrap();
        assert!(text.starts_with(&upgrade(GLOBAL).unwrap()), "{text}");
        assert!(
            text.contains(
                "[[worktree.tasks.list]]\nlabel = \"dev\"\ncommand = \"bun\"\nargs = [\"run\", \"dev\"]\n\n[[worktree.tasks.list]]\nlabel = \"test\""
            ),
            "{text}"
        );

        edit.remove_entry(TASKS, &Selector::matching("label=dev").unwrap())
            .unwrap();
        let text = fs::read_to_string(sources.global_file()).unwrap();
        assert!(
            !text.contains("\"dev\"") && text.contains("label = \"test\""),
            "{text}"
        );
        assert!(matches!(
            edit.remove_entry(TASKS, &Selector::Index(1)),
            Err(EditError::NoMatch { .. })
        ));
        edit.remove_entry(TASKS, &Selector::Index(0)).unwrap();
        assert_eq!(
            fs::read_to_string(sources.global_file()).ok(),
            upgrade(GLOBAL)
        );

        for _ in 0..4 {
            edit.undo().unwrap();
        }
        assert_eq!(
            fs::read_to_string(sources.global_file()).ok(),
            upgrade(GLOBAL)
        );
    }

    #[test]
    fn a_subagent_is_added_changed_in_one_project_and_unset() {
        let tmp = tempfile::tempdir().unwrap();
        let sources = sources(tmp.path());
        let global = ConfigEdit::new(&sources, Scope::Global).unwrap();
        let project = ConfigEdit::new(&sources, Scope::Project).unwrap();
        let coder = r#"{"description":"Writes code","agent":"omp"}"#;

        // Nothing to complete it yet.
        assert!(matches!(
            project.set("subagents.coder.model", "opus"),
            Err(EditError::Invalid(errors)) if errors[0].contains("config add subagents.coder")
        ));
        assert!(matches!(
            global.add("subagents.send", coder),
            Err(EditError::Invalid(errors)) if errors[0].contains("reserved")
        ));
        assert!(matches!(
            global.add("subagents.coder", r#"{"description":"x","agent":"gemini"}"#),
            Err(EditError::BadValue { reason, .. }) if reason.contains("omp, claude, codex, agy")
        ));
        assert!(!global.file().exists() && !project.file().exists());

        let text = global.add("subagents.coder", coder).unwrap();
        assert!(
            text.contains("[subagents.coder]\ndescription = \"Writes code\"\nagent = \"omp\"\n"),
            "{text}"
        );
        assert!(matches!(
            global.add("subagents.coder", coder),
            Err(EditError::BadValue { reason, .. }) if reason.contains("config set")
        ));
        let text = project.set("subagents.coder.model", "opus").unwrap();
        assert!(
            text.contains("[subagents.coder]\nmodel = \"opus\""),
            "{text}"
        );
        let text = project.set("subagents.coder.write", "false").unwrap();
        assert!(text.contains("write = false"), "{text}");
        let text = project.set("subagents.use", "ask").unwrap();
        assert!(text.contains("[subagents]\nuse = \"ask\""), "{text}");

        project.unset("subagents.use").unwrap();
        let text = project.unset("subagents.coder").unwrap();
        assert!(!text.contains("subagents"), "{text}");
        assert!(matches!(
            global.unset("subagents.coder.agent"),
            Err(EditError::Invalid(_))
        ));
        let text = global.unset("subagents.coder").unwrap();
        assert!(!text.contains("subagents"), "{text}");
    }

    #[test]
    fn roles_and_policies_by_role_are_set_checked_and_unset() {
        let tmp = tempfile::tempdir().unwrap();
        let sources = sources(tmp.path());
        let global = ConfigEdit::new(&sources, Scope::Global).unwrap();
        let project = ConfigEdit::new(&sources, Scope::Project).unwrap();
        let bad = |result: Result<String, EditError>, expected: &str| {
            assert!(
                matches!(&result, Err(EditError::BadValue { reason, .. }) if reason.contains(expected)),
                "{expected}: {result:?}"
            );
        };
        let task = |roles: &str| {
            format!(r#"{{"description":"Codes","agent":"claude","roles":{roles},"explicit":true}}"#)
        };
        bad(
            global.add("subagents.task", &task(r#"["kid"]"#)),
            "`roles`: expected a list of roles among master, rexomp_tab, child_tab",
        );
        bad(
            global.add("subagents.task", &task("[]")),
            "`enabled = false`",
        );
        let text = global
            .add("subagents.task", &task(r#"["rexomp_tab"]"#))
            .unwrap();
        assert!(
            text.contains("roles = [\"rexomp_tab\"]\nexplicit = true\n"),
            "{text}"
        );

        let roles = "subagents.task.roles";
        for (raw, written) in [
            ("child_tab", "roles = [\"child_tab\"]"),
            ("rexomp_tab, ask", "roles = [\"rexomp_tab\", \"ask\"]"),
            (r#"["master"]"#, "roles = [\"master\"]"),
        ] {
            let text = project.set(roles, raw).unwrap();
            assert!(text.contains(written), "{text}");
        }
        bad(project.set(roles, "kid"), "found \"kid\"");
        bad(project.set(roles, "[]"), "`enabled = false`");

        let policy = "subagents.use_by_role.child_tab";
        let text = project.set(policy, "native").unwrap();
        assert!(
            text.contains("[subagents.use_by_role]\nchild_tab = \"native\""),
            "{text}"
        );
        bad(project.set(policy, "never"), "off, native");
        bad(
            project.set("subagents.use_by_role.kid", "native"),
            "unknown role; expected one of master",
        );
        bad(
            project.set("subagents.use_by_role", "native"),
            "is a table; set one of its keys",
        );
        bad(
            global.add("subagents.use_by_role", &task(r#"["ask"]"#)),
            "config set",
        );
        project.unset(policy).unwrap();
        let text = project.unset(roles).unwrap();
        assert!(!text.contains("subagents"), "{text}");
    }

    #[test]
    fn add_and_remove_refuse_what_the_schema_or_the_list_does_not_allow() {
        let tmp = tempfile::tempdir().unwrap();
        let sources = sources(tmp.path());
        let edit = ConfigEdit::new(&sources, Scope::Project).unwrap();
        for json in [
            r#"{"label":"dev","comand":"bun"}"#,
            r#"{"label":"dev","args":"run dev"}"#,
            r#"{}"#,
            "label=dev",
        ] {
            assert!(
                matches!(edit.add(TASKS, json), Err(EditError::BadValue { .. })),
                "{json}"
            );
        }
        assert!(matches!(
            edit.add("user.name", r#"{"label":"x"}"#),
            Err(EditError::BadValue { .. })
        ));
        assert!(matches!(
            edit.set(TASKS, "[]"),
            Err(EditError::BadValue { reason, .. }) if reason.contains("config add")
        ));
        assert!(matches!(
            edit.remove_entry(TASKS, &Selector::Index(0)),
            Err(EditError::NotSet(_))
        ));
        assert!(!edit.file().exists());

        edit.add(TASKS, r#"{"label":"dev","command":"a"}"#).unwrap();
        edit.add(TASKS, r#"{"label":"dev","command":"b"}"#).unwrap();
        assert!(matches!(
            edit.remove_entry(TASKS, &Selector::matching("label=dev").unwrap()),
            Err(EditError::NoMatch { .. })
        ));
    }
}
