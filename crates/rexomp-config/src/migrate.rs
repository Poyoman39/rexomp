use std::fs;
use std::io;
use std::path::Path;

use toml_edit::{DocumentMut, Item, Key, Table, Value};

use crate::version;

type Step = fn(Table) -> Table;

const STEPS: &[(&str, Step)] = &[("1.4", rexomp_tab)];

const REXOMP_TAB: &[(&[&str], &str)] = &[
    (&["models", "worker"], "rexomp_tab"),
    (&["worker"], "rexomp_tab"),
];

pub fn upgrade(text: &str) -> Option<String> {
    migrated(text).map(|doc| stamped(doc).to_string())
}

pub(crate) fn in_memory(text: &str) -> Option<String> {
    migrated(text).map(|doc| doc.to_string())
}

pub fn write_all(config_home: &Path) -> Vec<String> {
    let rexomp = config_home.join("rexomp");
    let projects = fs::read_dir(rexomp.join("projects"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path().join("config.toml"));
    std::iter::once(rexomp.join("config.toml"))
        .chain(projects)
        .filter(|file| file.is_file())
        .filter_map(|file| {
            write(&file)
                .err()
                .map(|error| format!("cannot upgrade {}: {error}", file.display()))
        })
        .collect()
}

fn write(file: &Path) -> io::Result<()> {
    let Some(upgraded) = upgrade(&fs::read_to_string(file)?) else {
        return Ok(());
    };
    fs::copy(file, file.with_extension("toml.bak"))?;
    let tmp = file.with_extension(format!("toml.{}.tmp", std::process::id()));
    fs::write(&tmp, upgraded)?;
    fs::set_permissions(&tmp, fs::metadata(file)?.permissions())?;
    fs::rename(&tmp, file)
}

fn migrated(text: &str) -> Option<DocumentMut> {
    let mut doc = text.parse::<DocumentMut>().ok()?;
    let v = doc.get("v").and_then(Item::as_str).map(str::to_owned);
    if !version::is_before(v.as_deref(), &version::current()) {
        return None;
    }
    let root = STEPS
        .iter()
        .filter(|(since, _)| version::is_before(v.as_deref(), since))
        .fold(std::mem::take(doc.as_table_mut()), |root, (_, step)| {
            step(root)
        });
    *doc.as_table_mut() = root;
    Some(doc)
}

pub(crate) fn stamped(mut doc: DocumentMut) -> DocumentMut {
    let current = Value::from(version::current());
    match doc.get_mut("v").and_then(Item::as_value_mut) {
        Some(v) => {
            let decor = v.decor().clone();
            *v = current;
            *v.decor_mut() = decor;
        }
        None => {
            let rest = drained(doc.as_table_mut());
            doc.insert("v", Item::Value(current));
            doc.as_table_mut()
                .extend(rest.into_iter().filter(|(key, _)| key.get() != "v"));
        }
    }
    doc
}

fn rexomp_tab(root: Table) -> Table {
    within_key(section(root), "projects", |projects| {
        mapped(projects, |key, item| (key, within(item, section)))
    })
}

fn section(table: Table) -> Table {
    REXOMP_TAB
        .iter()
        .fold(table, |table, (path, to)| renamed(table, path, to))
}

fn renamed(table: Table, path: &[&str], to: &str) -> Table {
    match path {
        [from] if table.contains_key(from) && !table.contains_key(to) => {
            mapped(table, |key, item| {
                if key.get() == *from {
                    let new = Key::new(to)
                        .with_leaf_decor(key.leaf_decor().clone())
                        .with_dotted_decor(key.dotted_decor().clone());
                    (new, item)
                } else {
                    (key, item)
                }
            })
        }
        [] | [_] => table,
        [parent, rest @ ..] => within_key(table, parent, |child| renamed(child, rest, to)),
    }
}

fn drained(table: &mut Table) -> Vec<(Key, Item)> {
    let names: Vec<String> = table.iter().map(|(name, _)| name.to_owned()).collect();
    names
        .iter()
        .filter_map(|name| table.remove_entry(name))
        .collect()
}

fn mapped(mut table: Table, entry: impl Fn(Key, Item) -> (Key, Item)) -> Table {
    let entries = drained(&mut table);
    table.extend(entries.into_iter().map(|(key, item)| entry(key, item)));
    table
}

fn within_key(mut table: Table, key: &str, change: impl FnOnce(Table) -> Table) -> Table {
    if let Some(item) = table.get_mut(key) {
        *item = within(std::mem::take(item), change);
    }
    table
}

fn within(item: Item, change: impl FnOnce(Table) -> Table) -> Item {
    match item {
        Item::Table(table) => Item::Table(change(table)),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{upgrade, write_all};
    use crate::version::current;

    const OLD: &str = r#"# rexomp settings
[user]
name = "Jonas"

[models]
# my model
worker = "sonnet" # fast
ask = "opus"

[worker]
respawn_note = "message"

[projects."/x"]
models.worker = "haiku"
"#;

    #[test]
    fn upgrade_renames_the_old_keys_keeps_comments_and_stamps_v() {
        assert_eq!(
            upgrade(OLD),
            Some(format!(
                r#"v = "{}"
# rexomp settings
[user]
name = "Jonas"

[models]
# my model
rexomp_tab = "sonnet" # fast
ask = "opus"

[rexomp_tab]
respawn_note = "message"

[projects."/x"]
models.rexomp_tab = "haiku"
"#,
                current()
            ))
        );
    }

    #[test]
    fn upgrade_leaves_current_newer_and_unparsable_files_alone() {
        let current = format!("v = \"{}\"\n[models]\nworker = \"x\"\n", current());
        assert_eq!(upgrade(&current), None);
        assert_eq!(upgrade("v = \"99.0\"\n[worker]\n"), None);
        assert_eq!(upgrade("[models\n"), None);
    }

    #[test]
    fn write_all_upgrades_the_global_and_project_files_and_keeps_a_backup() {
        let tmp = tempfile::tempdir().unwrap();
        let rexomp = tmp.path().join("rexomp");
        let project = rexomp.join("projects/app/config.toml");
        let upgraded = rexomp.join("projects/new/config.toml");
        let stamped = format!("v = \"{}\"\n", current());
        fs::create_dir_all(rexomp.join("projects/app")).unwrap();
        fs::create_dir_all(rexomp.join("projects/new")).unwrap();
        fs::create_dir_all(rexomp.join("projects/empty")).unwrap();
        fs::write(rexomp.join("config.toml"), OLD).unwrap();
        fs::write(&project, "[models]\nworker = \"p\"\n").unwrap();
        fs::write(&upgraded, &stamped).unwrap();

        assert_eq!(write_all(tmp.path()), Vec::<String>::new());
        assert_eq!(
            fs::read_to_string(rexomp.join("config.toml")).ok(),
            upgrade(OLD)
        );
        assert_eq!(
            fs::read_to_string(rexomp.join("config.toml.bak")).unwrap(),
            OLD
        );
        assert_eq!(
            fs::read_to_string(&project).unwrap(),
            format!("{stamped}[models]\nrexomp_tab = \"p\"\n")
        );
        assert_eq!(fs::read_to_string(&upgraded).unwrap(), stamped);
        assert!(!upgraded.with_extension("toml.bak").exists());
    }
}
