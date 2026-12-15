use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rexomp_config::version::{current, is_before};
use rexomp_exec::atomic::Atomic;
use toml_edit::{DocumentMut, Item, value};

pub fn upgrade(text: &str) -> Option<String> {
    let mut doc = text.parse::<DocumentMut>().ok()?;
    let v = doc.get("v").and_then(Item::as_str);
    let current = current();
    if !is_before(v, &current) {
        return None;
    }
    let root = doc.as_table_mut();
    match root.get_mut("v") {
        Some(item) => *item = value(current),
        None => {
            root.insert("v", value(current));
        }
    }
    Some(doc.to_string())
}

pub fn write_all(dashboard_dir: &Path) -> Vec<String> {
    let projects = std::fs::read_dir(dashboard_dir.join("projects"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"));
    std::iter::once(dashboard_dir.join("dashboard.toml"))
        .chain(projects)
        .filter_map(|file| {
            write(&file)
                .err()
                .map(|error| format!("could not upgrade {}: {error}", file.display()))
        })
        .collect()
}

fn write(file: &Path) -> std::io::Result<()> {
    let text = match std::fs::read_to_string(file) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        text => text?,
    };
    let Some(upgraded) = upgrade(&text) else {
        return Ok(());
    };
    std::fs::write(sibling(file, ".bak"), &text)?;
    Atomic::write_mode(
        file.parent().unwrap_or(Path::new(".")),
        file,
        upgraded.as_bytes(),
        0o644,
    )
}

fn sibling(file: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(file.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use toml_edit::DocumentMut;

    use super::upgrade;

    #[test]
    fn an_unstamped_dashboard_gets_v_once() {
        let upgraded = upgrade("[views.master]\nframe = \"rounded\"\n").unwrap();
        let doc = upgraded.parse::<DocumentMut>().unwrap();
        assert_eq!(
            doc["v"].as_str(),
            Some(rexomp_config::version::current().as_str())
        );
        assert_eq!(doc["views"]["master"]["frame"].as_str(), Some("rounded"));
        assert_eq!(upgrade(&upgraded), None);
    }
}
