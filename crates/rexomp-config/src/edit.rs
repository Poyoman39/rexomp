//! `config set|unset|undo` (§19): edits one config file in place with `toml_edit`, so comments,
//! formatting and rexomp 0.x tables survive. A change is validated with the loader's own rules
//! before anything is written, and the previous version is kept for undo.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use toml_edit::{Array, DocumentMut, Item, Table, Value as TomlValue};

use crate::history::Versioned;
use crate::load::{Files, RealFiles, Sources, build};
use crate::schema::{self, Kind, Severity};

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error("unknown key `{0}` (see `rexomp-next config show` for the keys)")]
    UnknownKey(String),
    #[error("`{key}`: {reason}")]
    BadValue { key: String, reason: String },
    #[error("{} does not parse, so it was not changed: {reason}", file.display())]
    Unparsable { file: PathBuf, reason: String },
    #[error("refused, nothing written:\n{}", .0.join("\n"))]
    Invalid(Vec<String>),
    #[error("`{0}` is not set in this file")]
    NotSet(String),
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
            Scope::Project => sources
                .config_home
                .join("rexomp")
                .join("projects")
                .join(&sources.project.as_ref()?.name)
                .join("config.toml"),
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

    fn document(&self) -> Result<(String, DocumentMut), EditError> {
        let text = self
            .file
            .read()
            .map_err(|e| self.io(e))?
            .unwrap_or_default();
        let doc = text
            .parse::<DocumentMut>()
            .map_err(|e| EditError::Unparsable {
                file: self.file.file().to_path_buf(),
                reason: e.message().to_owned(),
            })?;
        Ok((text, doc))
    }

    /// Sets `key` (dotted) to `raw`, typed by the schema. Returns the new file text.
    pub fn set(&self, key: &str, raw: &str) -> Result<String, EditError> {
        let path: Vec<&str> = key.split('.').collect();
        let value = Self::value(key, &path, raw)?;
        let (_, mut doc) = self.document()?;
        let (last, parents) = path
            .split_last()
            .ok_or_else(|| EditError::UnknownKey(key.to_owned()))?;
        let mut table: &mut Table = doc.as_table_mut();
        for segment in parents {
            let entry = table
                .entry(segment)
                .or_insert_with(|| Item::Table(Table::new()));
            table = entry.as_table_mut().ok_or_else(|| EditError::BadValue {
                key: key.to_owned(),
                reason: format!(
                    "`{segment}` is not a table in {}",
                    self.file.file().display()
                ),
            })?;
        }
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

    pub fn unset(&self, key: &str) -> Result<String, EditError> {
        let path: Vec<&str> = key.split('.').collect();
        let (_, mut doc) = self.document()?;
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
        self.file
            .undo()
            .map_err(|e| self.io(e))?
            .ok_or(EditError::NothingToUndo)
    }

    /// `raw` as the TOML value the schema expects at `path`.
    fn value(key: &str, path: &[&str], raw: &str) -> Result<TomlValue, EditError> {
        let owned: Vec<String> = path.iter().map(|s| (*s).to_owned()).collect();
        let bad = |reason: String| EditError::BadValue {
            key: key.to_owned(),
            reason,
        };
        let free_form = path.len() >= 3 && path[0] == "plugins";
        let kind = match schema::kind_at(&owned) {
            Some(kind) => kind,
            None if free_form => {
                return Ok(format!("v = {raw}")
                    .parse::<DocumentMut>()
                    .ok()
                    .and_then(|doc| doc.get("v").and_then(Item::as_value).cloned())
                    .unwrap_or_else(|| raw.into()));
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
            Kind::StrList => {
                let items = raw.trim().trim_start_matches('[').trim_end_matches(']');
                let mut array = Array::new();
                for item in items
                    .split(',')
                    .map(|s| s.trim().trim_matches('"'))
                    .filter(|s| !s.is_empty())
                {
                    array.push(item);
                }
                Ok(TomlValue::Array(array))
            }
            Kind::Table(_) | Kind::Plugins => {
                Err(bad("is a table; set one of its keys".to_owned()))
            }
            Kind::TableList(_) => Err(bad("is a list of tables; edit it in the file".to_owned())),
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

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{ConfigEdit, EditError, Scope};
    use crate::load::{Project, Sources};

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
        assert!(text.starts_with("# my settings\n[user]\nname = \"Jonas\" # me\n"));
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
        assert_eq!(fs::read_to_string(sources.global_file()).unwrap(), GLOBAL);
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
        edit.set("models.worker", "sonnet").unwrap();
        assert!(edit.file().ends_with("projects/demo/config.toml"));
        edit.set("plugins.enabled", "scripts, zed").unwrap();
        assert!(
            fs::read_to_string(edit.file())
                .unwrap()
                .contains("enabled = [\"scripts\", \"zed\"]")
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
}
