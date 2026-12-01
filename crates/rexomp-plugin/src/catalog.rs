//! Discovery (§16.5): the built-ins, then `$XDG_CONFIG_HOME/rexomp/plugins/<name>/plugin.toml`.
//! Only manifests are read here; nothing runs.

use std::path::Path;

use crate::builtin;
use crate::manifest::Manifest;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub builtin: bool,
    /// Why it cannot load: a bad manifest, another API major, a name taken.
    pub manifest: Result<Manifest, String>,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub entries: Vec<Entry>,
}

impl Catalog {
    pub fn discover(plugins_dir: &Path) -> Catalog {
        let mut entries: Vec<Entry> = builtin::NAMES
            .iter()
            .map(|name| Entry {
                name: (*name).to_owned(),
                builtin: true,
                manifest: builtin::manifest(name).ok_or_else(|| "bad built-in".to_owned()),
            })
            .collect();
        let mut user: Vec<Entry> = std::fs::read_dir(plugins_dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().join("plugin.toml").is_file())
            .filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_owned();
                let manifest = if builtin::NAMES.contains(&name.as_str()) {
                    Err(format!("{name}: the name of a built-in plugin"))
                } else {
                    Manifest::read(&entry.path().join("plugin.toml")).map_err(|e| e.to_string())
                };
                Some(Entry {
                    name,
                    builtin: false,
                    manifest,
                })
            })
            .collect();
        user.sort_by(|a, b| a.name.cmp(&b.name));
        entries.extend(user);
        Catalog { entries }
    }

    pub fn get(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_builtins_and_user_plugins_and_explains_bad_ones() {
        let tmp = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| {
            std::fs::create_dir_all(tmp.path().join(name)).unwrap();
            std::fs::write(tmp.path().join(name).join("plugin.toml"), text).unwrap();
        };
        write(
            "deploy-panel",
            "name = \"deploy-panel\"\nversion = \"1\"\napi = 1\ncommand = [\"x\"]\n",
        );
        write("old", "name = \"old\"\nversion = \"1\"\napi = 9\n");
        write("zed", "name = \"zed\"\nversion = \"1\"\napi = 1\n");
        std::fs::create_dir_all(tmp.path().join("empty")).unwrap();
        let catalog = Catalog::discover(tmp.path());
        let names: Vec<&str> = catalog.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "issues",
                "personas",
                "scripts",
                "usage",
                "zed",
                "deploy-panel",
                "old",
                "zed"
            ]
        );
        assert!(catalog.get("deploy-panel").unwrap().manifest.is_ok());
        assert!(
            catalog.entries[6]
                .manifest
                .as_ref()
                .unwrap_err()
                .contains("plugin API 9")
        );
        assert!(
            catalog.entries[7]
                .manifest
                .as_ref()
                .unwrap_err()
                .contains("built-in")
        );
        assert!(catalog.get("zed").unwrap().builtin, "the built-in wins");
    }
}
