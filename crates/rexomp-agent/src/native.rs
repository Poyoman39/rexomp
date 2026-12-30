//! The subagent types a harness gets at launch: the definitions that name the caller's own harness,
//! run by its own subagent tool instead of `rexomp sub`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Map, Value, json};

/// What the hooks know of these types: `{<name>: {"write": bool, "model"?: string}}`.
pub const NATIVES_ENV: &str = "REXOMP_NATIVE_SUBAGENTS";

/// A definition as a type of the caller's own subagent tool.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct NativeAgent {
    pub name: String,
    pub description: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub write: bool,
    /// Its whole role prompt, `subagents.<name>.prompt` included.
    pub prompt: String,
}

/// The types of one launch, and the folder of their files.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Natives {
    pub agents: Vec<NativeAgent>,
    pub dir: PathBuf,
}

impl Natives {
    const KEPT: Duration = Duration::from_secs(30 * 24 * 3600);

    /// The value of [`NATIVES_ENV`].
    pub fn env(&self) -> String {
        let types: Map<String, Value> = self
            .agents
            .iter()
            .map(|agent| {
                let mut held = json!({ "write": agent.write });
                if let Some(model) = &agent.model {
                    held["model"] = json!(model);
                }
                (agent.name.clone(), held)
            })
            .collect();
        Value::Object(types).to_string()
    }

    /// Writes `files` in a folder of `root` named by their content: a live agent reads its own again
    /// at each call, so another launch with other definitions must not change them.
    pub fn write(root: &Path, kind: &str, files: &[(String, String)]) -> io::Result<PathBuf> {
        let dir = root.join(format!("{kind}-{:016x}", hash(files)));
        if !dir.is_dir() {
            Self::prune(root);
            write_package(
                &dir,
                files
                    .iter()
                    .map(|(path, text)| (path.as_str(), text.as_str())),
            )?;
        }
        // What `prune` goes by.
        let _ = fs::File::open(&dir).and_then(|dir| dir.set_modified(SystemTime::now()));
        Ok(dir)
    }

    fn prune(root: &Path) {
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            let is_old = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > Self::KEPT));
            if is_old {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

fn hash(files: &[(String, String)]) -> u64 {
    files
        .iter()
        .flat_map(|(path, text)| path.bytes().chain([0]).chain(text.bytes()).chain([0]))
        .fold(0xcbf2_9ce4_8422_2325u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

/// Writes `dir` whole: its files go to a temporary folder beside it, renamed into place.
pub(crate) fn write_package<'a>(
    dir: &Path,
    files: impl Iterator<Item = (&'a str, &'a str)>,
) -> io::Result<()> {
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.with_file_name(format!(".{name}.{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    for (path, content) in files {
        let file = tmp.join(path);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(file, content)?;
    }
    match fs::rename(&tmp, dir) {
        // Another launch won the race with identical content.
        Err(_) if dir.is_dir() => {
            let _ = fs::remove_dir_all(&tmp);
            Ok(())
        }
        other => other,
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::NativeAgent;

    /// Text every format has to escape.
    pub const HARD: &str = "Says \"hi\": it's\n---\nmodel: x\n\ttab \\n é 🚀 # {{slug}}";

    pub fn agent(name: &str) -> NativeAgent {
        NativeAgent {
            name: name.to_owned(),
            description: HARD.to_owned(),
            model: Some("m/x".to_owned()),
            effort: Some("high".to_owned()),
            write: true,
            prompt: HARD.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{Duration, SystemTime};

    use serde_json::{Value, json};

    use super::testing::agent;
    use super::{NativeAgent, Natives};

    #[test]
    fn a_folder_is_kept_for_the_same_files_and_never_changed_for_others() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("native");
        let write = |text: &str| {
            Natives::write(&root, "omp", &[("agents/a.md".to_owned(), text.to_owned())]).unwrap()
        };
        let first = write("one");
        fs::write(first.join("marker"), "").unwrap();
        assert_eq!(write("one"), first);
        assert!(first.join("marker").exists());
        let second = write("two");
        assert_ne!(second, first);
        assert_eq!(
            fs::read_to_string(first.join("agents/a.md")).unwrap(),
            "one"
        );

        let old = SystemTime::now() - Duration::from_secs(31 * 24 * 3600);
        fs::File::open(&first).unwrap().set_modified(old).unwrap();
        write("three");
        assert!(!first.exists() && second.exists());
    }

    #[test]
    fn the_hooks_get_the_names_the_rights_and_the_models() {
        let natives = Natives {
            agents: vec![
                agent("coder"),
                NativeAgent {
                    model: None,
                    write: false,
                    ..agent("reader")
                },
            ],
            dir: "/n".into(),
        };
        assert_eq!(
            serde_json::from_str::<Value>(&natives.env()).unwrap(),
            json!({"coder": {"write": true, "model": "m/x"}, "reader": {"write": false}})
        );
    }
}
