use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use rexomp_exec::atomic::Atomic;
use toml_edit::{DocumentMut, Item, Key, Table, Value};

use crate::version;

pub fn upgrade(text: &str) -> Option<String> {
    migrated(text).map(|doc| stamped(doc).to_string())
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
    Atomic::write_mode(
        file.parent().unwrap_or(Path::new(".")),
        file,
        upgraded.as_bytes(),
        fs::metadata(file)?.permissions().mode(),
    )
}

fn migrated(text: &str) -> Option<DocumentMut> {
    let doc = text.parse::<DocumentMut>().ok()?;
    let v = doc.get("v").and_then(Item::as_str);
    version::is_before(v, &version::current()).then_some(doc)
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

fn drained(table: &mut Table) -> Vec<(Key, Item)> {
    let names: Vec<String> = table.iter().map(|(name, _)| name.to_owned()).collect();
    names
        .iter()
        .filter_map(|name| table.remove_entry(name))
        .collect()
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
rexomp_tab = "sonnet" # fast
ask = "opus"
"#;

    #[test]
    fn upgrade_keeps_comments_and_stamps_v() {
        assert_eq!(upgrade(OLD), Some(format!("v = \"{}\"\n{OLD}", current())));
    }

    #[test]
    fn upgrade_leaves_current_newer_and_unparsable_files_alone() {
        let current = format!("v = \"{}\"\n[models]\nrexomp_tab = \"x\"\n", current());
        assert_eq!(upgrade(&current), None);
        assert_eq!(upgrade("v = \"99.0\"\n[rexomp_tab]\n"), None);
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
        fs::write(&project, "[models]\nrexomp_tab = \"p\"\n").unwrap();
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
