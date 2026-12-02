use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rexomp_config::version::{current, is_before};
use toml_edit::visit_mut::{self, VisitMut};
use toml_edit::{DocumentMut, Formatted, Item, Key, KeyMut, value};

type Step = fn(&mut DocumentMut);

const STEPS: [(&str, Step); 1] = [("1.4", rename_rexomp_tabs)];

const SOURCES: [(&str, &str); 8] = [
    ("workers.active", "rexomp_tabs.active"),
    ("workers.worktrees", "rexomp_tabs.worktrees"),
    ("workers.done_week", "rexomp_tabs.done_week"),
    ("worker.tasks", "rexomp_tab.tasks"),
    ("worker.task", "rexomp_tab.task"),
    ("worker.pr", "rexomp_tab.pr"),
    ("worker.upstream", "rexomp_tab.upstream"),
    ("worker.screenshots", "rexomp_tab.screenshots"),
];

const SOURCE_PREFIXES: [&str; 2] = ["builtin:", "source:"];

const FIELD_TEMPLATES: [(&str, &str); 2] =
    [("{worker}", "{rexomp_tab}"), ("{worker|", "{rexomp_tab|")];

const FIELD_KEYS: [&str; 3] = ["field", "by", "group_by"];

pub fn upgrade(text: &str) -> Option<String> {
    let mut doc = text.parse::<DocumentMut>().ok()?;
    let v = doc.get("v").and_then(Item::as_str).map(str::to_owned);
    let current = current();
    let steps: Vec<Step> = STEPS
        .iter()
        .filter(|(version, _)| is_before(v.as_deref(), version))
        .map(|(_, step)| *step)
        .collect();
    if steps.is_empty() && !is_before(v.as_deref(), &current) {
        return None;
    }
    steps.iter().for_each(|step| step(&mut doc));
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
    let tmp = sibling(file, ".tmp");
    std::fs::write(&tmp, upgraded)?;
    std::fs::rename(&tmp, file)
}

fn sibling(file: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(file.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

fn rename_rexomp_tabs(doc: &mut DocumentMut) {
    let root = doc.as_table_mut();
    if let Some((key, _)) = root
        .remove_entry("version")
        .filter(|_| !root.contains_key("v"))
    {
        root.insert_formatted(
            &Key::new("v").with_leaf_decor(key.leaf_decor().clone()),
            value(current()),
        );
    }
    if let Some(views) = root.get_mut("views").and_then(Item::as_table_like_mut)
        && let Some(view) = views.remove("worker")
    {
        views.insert("rexomp_tab", view);
    }
    Renames.visit_document_mut(doc);
}

struct Renames;

impl VisitMut for Renames {
    fn visit_table_like_kv_mut(&mut self, key: KeyMut<'_>, node: &mut Item) {
        if FIELD_KEYS.contains(&key.get()) && node.as_str() == Some("worker") {
            *node = value("rexomp_tab");
        }
        visit_mut::visit_table_like_kv_mut(self, key, node);
    }

    fn visit_string_mut(&mut self, node: &mut Formatted<String>) {
        if !node.value().contains("worker") {
            return;
        }
        let sources = SOURCE_PREFIXES.iter().flat_map(|prefix| {
            SOURCES
                .iter()
                .map(move |(old, new)| (format!("{prefix}{old}"), format!("{prefix}{new}")))
        });
        let fields = FIELD_TEMPLATES
            .iter()
            .map(|(old, new)| ((*old).to_owned(), (*new).to_owned()));
        let renamed = sources
            .chain(fields)
            .fold(node.value().clone(), |text, (old, new)| {
                text.replace(&old, &new)
            });
        let decor = node.decor().clone();
        *node = Formatted::new(renamed);
        *node.decor_mut() = decor;
    }
}

#[cfg(test)]
mod tests {
    use super::upgrade;

    const OLD: &str = r#"# My dashboard.
version = 1

[views.worker]
frame = "rounded"

[views.master]
header = { right = "{source:workers.done_week|count} done" }

[panels.active]
source = "builtin:workers.active"
row_action = { action = "jump", target = "{worker}" }
"#;

    #[test]
    fn a_1_4_dashboard_gets_the_rexomp_tab_names_and_v() {
        let current = rexomp_config::version::current();
        let upgraded = upgrade(OLD).unwrap();
        assert_eq!(
            upgraded,
            format!(
                r#"# My dashboard.
v = "{current}"

[views.rexomp_tab]
frame = "rounded"

[views.master]
header = {{ right = "{{source:rexomp_tabs.done_week|count}} done" }}

[panels.active]
source = "builtin:rexomp_tabs.active"
row_action = {{ action = "jump", target = "{{rexomp_tab}}" }}
"#
            )
        );
        assert_eq!(upgrade(&upgraded), None);
    }
}
