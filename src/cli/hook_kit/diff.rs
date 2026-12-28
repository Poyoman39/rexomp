use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::Duration;

use rexomp_exec::{Cmd, Runner, System};

use super::files::SessionFiles;

const BASELINE: &str = "baseline.json";
const WARNED: &str = "warned";
const GIT: Duration = Duration::from_secs(3);

/// Each changed path of a checkout with its git status, size and mtime.
type RepoState = BTreeMap<String, String>;

/// The warning of the roles that must not change the main checkout (§14.4).
pub struct DiffCheck<'a> {
    pub role: &'a str,
    pub root: &'a Path,
    pub files: &'a SessionFiles,
}

impl DiffCheck<'_> {
    /// Records the checkout's state, once per session.
    pub fn start(&self) {
        if self.files.path(BASELINE).exists() {
            return;
        }
        if let Some(json) =
            Self::read(self.root).and_then(|state| serde_json::to_string(&state).ok())
        {
            let _ = self.files.write(BASELINE, &json);
        }
    }

    /// What to tell the agent when the checkout changed since [`Self::start`], once per distinct
    /// state.
    pub fn warning(&self) -> Option<String> {
        let base: RepoState = serde_json::from_str(&self.files.read(BASELINE)?).ok()?;
        let now = Self::read(self.root)?;
        let changed: Vec<&String> = base
            .keys()
            .chain(now.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|file| base.get(*file) != now.get(*file))
            .collect();
        let state = changed
            .iter()
            .map(|file| format!("{file}={}", now.get(*file).map_or("", String::as_str)))
            .collect::<Vec<_>>()
            .join("\n");
        if state == self.files.read(WARNED).unwrap_or_default() {
            return None;
        }
        // Unrecorded, the same warning would come back at every stop.
        self.files.write(WARNED, &state).ok()?;
        (!changed.is_empty()).then(|| self.text(&changed, &base))
    }

    fn text(&self, changed: &[&String], base: &RepoState) -> String {
        let files = changed
            .iter()
            .map(|file| {
                let before = if base.contains_key(*file) {
                    " (already modified before this session started)"
                } else {
                    ""
                };
                format!("- {file}{before}")
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "rexomp: this {} session changed files of the main checkout, which it must not do:\n{files}\nUndo only your own changes to these files now. For a file already modified before this session, undo only your edit and keep the rest. Never touch other files, and never use git checkout, reset, stash or clean here.",
            self.role
        )
    }

    fn read(root: &Path) -> Option<RepoState> {
        let status = System
            .run(
                &Cmd::git(GIT)
                    .arg("-C")
                    .arg(root)
                    .args(["status", "--porcelain=v1", "-z"]),
            )
            .ok()
            .filter(|output| output.success())?;
        Some(
            Self::entries(&status.stdout)
                .into_iter()
                .map(|(code, file)| {
                    let stamp = fs::metadata(root.join(file)).map_or_else(
                        |_| "-".to_owned(),
                        |meta| format!("{}:{}.{}", meta.size(), meta.mtime(), meta.mtime_nsec()),
                    );
                    (file.to_owned(), format!("{code}:{stamp}"))
                })
                .collect(),
        )
    }

    /// The entries of `git status --porcelain=v1 -z`.
    fn entries(porcelain: &str) -> Vec<(&str, &str)> {
        let mut parts = porcelain.split('\0');
        let mut entries = Vec::new();
        while let Some(part) = parts.next() {
            let (Some(code), Some(file)) = (part.get(..2), part.get(3..)) else {
                continue;
            };
            entries.push((code, file));
            // A rename or copy is followed by its source path.
            if code.starts_with(['R', 'C']) {
                parts.next();
            }
        }
        entries
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    use rexomp_agent::AgentKind;
    use rexomp_store::paths::StateDir;

    use super::{DiffCheck, SessionFiles};

    fn git(root: &Path, args: &[&str]) {
        let done = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .unwrap();
        assert!(done.status.success(), "git {args:?}");
    }

    #[test]
    fn a_renamed_file_is_listed_once_without_its_source_path() {
        assert_eq!(
            DiffCheck::entries("R  new name.ts\0Rold.ts\0 M a.ts\0"),
            [("R ", "new name.ts"), (" M", "a.ts")]
        );
    }

    #[test]
    fn a_change_of_the_checkout_is_told_once_per_distinct_state() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        fs::create_dir(&root).unwrap();
        git(&root, &["init", "-q"]);
        fs::write(root.join("dirty.txt"), "user").unwrap();
        let files = SessionFiles::new(
            &StateDir::new(tmp.path().join("state")),
            AgentKind::Codex,
            "s1",
        )
        .unwrap();
        let check = DiffCheck {
            role: "ask",
            root: &root,
            files: &files,
        };
        assert_eq!(check.warning(), None, "no baseline, no verdict");
        check.start();
        assert_eq!(check.warning(), None);

        fs::write(root.join("dirty.txt"), "user and agent").unwrap();
        fs::write(root.join("new.txt"), "agent").unwrap();
        check.start();
        let warning = check.warning().unwrap();
        assert!(warning.starts_with(
            "rexomp: this ask session changed files of the main checkout, which it must not do:\n- dirty.txt (already modified before this session started)\n- new.txt\nUndo only"
        ));
        assert_eq!(check.warning(), None, "already told");

        fs::write(root.join("new.txt"), "agent again").unwrap();
        assert!(check.warning().is_some());
    }
}
