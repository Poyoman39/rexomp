use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use toml::{Table, Value};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetupProgress {
    pub seen: Option<String>,
    pub done: Vec<String>,
    pub upgraded: Vec<String>,
}

fn get_strings(table: &Table, key: &str) -> Vec<String> {
    table
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn to_entry(key: &str, items: &[String]) -> Option<(String, Value)> {
    (!items.is_empty()).then(|| {
        (
            key.to_owned(),
            Value::Array(items.iter().cloned().map(Value::String).collect()),
        )
    })
}

impl SetupProgress {
    pub fn file(config_home: &Path) -> PathBuf {
        config_home.join("rexomp").join("setup.toml")
    }

    pub fn load(config_home: &Path) -> SetupProgress {
        fs::read_to_string(SetupProgress::file(config_home))
            .ok()
            .and_then(|text| text.parse::<Table>().ok())
            .map(|table| SetupProgress {
                seen: table.get("seen").and_then(Value::as_str).map(str::to_owned),
                done: get_strings(&table, "done"),
                upgraded: get_strings(&table, "upgraded"),
            })
            .unwrap_or_default()
    }

    pub fn save(&self, config_home: &Path) -> io::Result<()> {
        let file = SetupProgress::file(config_home);
        let parent = file.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let table = self
            .seen
            .iter()
            .map(|seen| ("seen".to_owned(), Value::String(seen.clone())))
            .chain(to_entry("done", &self.done))
            .chain(to_entry("upgraded", &self.upgraded))
            .collect::<Table>();
        let tmp = parent.join(format!(".setup.{}.tmp", std::process::id()));
        fs::write(&tmp, table.to_string())?;
        fs::rename(&tmp, &file)
    }
}

#[cfg(test)]
mod tests {
    use super::SetupProgress;

    #[test]
    fn saved_progress_loads_back() {
        let home = tempfile::tempdir().unwrap();
        let progress = SetupProgress {
            seen: Some("1.0.0-rc.1".to_owned()),
            done: vec!["settings".to_owned(), "templates".to_owned()],
            upgraded: vec!["issues".to_owned()],
        };
        progress.save(home.path()).unwrap();
        assert_eq!(SetupProgress::load(home.path()), progress);
        assert!(home.path().join("rexomp/setup.toml").is_file());
    }

    #[test]
    fn missing_or_invalid_file_is_a_first_run() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(SetupProgress::load(home.path()), SetupProgress::default());
        std::fs::create_dir_all(home.path().join("rexomp")).unwrap();
        std::fs::write(SetupProgress::file(home.path()), "seen = [").unwrap();
        assert_eq!(SetupProgress::load(home.path()), SetupProgress::default());
    }
}
