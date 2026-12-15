//! The memory tree on disk (§6): markdown files under `memory/`, their history, the files the core
//! generates, and the conflict copies. Only the core writes here, through the apply loop.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use rexomp_domain::calendar::Utc;
use rexomp_domain::clock::Clock;
use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::memory::{MemoryConflict, MemoryKit};
use rexomp_domain::state::State;

use rexomp_exec::atomic::Atomic;
use crate::clock::Millis;
use crate::error::{At, Result};
use crate::inbox::Inbox;
use crate::paths::StateDir;

const HISTORY: &str = ".history";
const CONFLICTS: &str = ".conflicts";
const INDEX: &str = "README.md";
const GENERATED_DIR: &str = "work";
/// Versions kept per file in `.history/` (§6.1).
pub const HISTORY_KEPT: usize = 50;

/// One saved version: `.history/<path>/<UTC stamp>-<rev>.md`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Version {
    pub stamp: String,
    pub rev: String,
    pub file: PathBuf,
}

/// Generated files one apply may have made stale.
pub(crate) struct Stale<'a> {
    pub index: bool,
    pub in_flight: bool,
    pub weeks: Vec<&'a str>,
}

pub struct MemoryFiles;

impl MemoryFiles {
    /// Every hand-written file of the tree: generated files, history and conflicts excluded.
    pub fn load(dir: &StateDir) -> Result<BTreeMap<String, String>> {
        let mut tree = BTreeMap::new();
        Self::walk(&dir.memory(), "", &mut tree)?;
        Ok(tree)
    }

    fn walk(dir: &Path, prefix: &str, tree: &mut BTreeMap<String, String>) -> Result<()> {
        let entries = match fs::read_dir(dir) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            other => other.at(dir)?,
        };
        for entry in entries {
            let entry = entry.at(dir)?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let path = entry.path();
            let relative = format!("{prefix}{name}");
            if name.starts_with('.') || (prefix.is_empty() && name == GENERATED_DIR) {
                continue;
            }
            if entry.file_type().at(&path)?.is_dir() {
                Self::walk(&path, &format!("{relative}/"), tree)?;
            } else if name.ends_with(".md") && relative != INDEX {
                match fs::read_to_string(&path) {
                    Ok(content) => {
                        tree.insert(relative, content);
                    }
                    // Removed by the core meanwhile; the overlay re-reads on change.
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error).at(&path),
                }
            }
        }
        Ok(())
    }

    /// Writes the files `old` names (path, content before) whose content differs in `new`: new
    /// contents first, removals last, so a crash never loses a moved file. Each overwritten or
    /// removed version is saved to `.history/`.
    pub(crate) fn project(
        dir: &StateDir,
        old: &[(String, Option<String>)],
        new: &State,
        kit: &dyn MemoryKit,
        clock: &dyn Clock,
        checkpoint: &mut dyn FnMut() -> Result<()>,
    ) -> Result<()> {
        let (writes, removals): (Vec<_>, Vec<_>) = old
            .iter()
            .filter(|(path, previous)| previous.as_ref() != new.memory.get(path))
            .partition(|(path, _)| new.memory.contains_key(path));
        for (path, previous) in writes.into_iter().chain(removals) {
            if let Some(previous) = previous {
                Self::save_version(dir, path, previous, kit, clock)?;
            }
            let file = dir.memory().join(path);
            match new.memory.get(path) {
                Some(content) => Self::write(dir, &file, content)?,
                None => match fs::remove_file(&file) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => {
                        return Err(error).at(&file);
                    }
                    _ => {}
                },
            }
            checkpoint()?;
        }
        Ok(())
    }

    /// Writes the generated files that differ from `state`: index, in-flight list and done log.
    pub fn derive(dir: &StateDir, state: &State, kit: &dyn MemoryKit) -> Result<()> {
        let stale = Stale {
            index: true,
            in_flight: true,
            weeks: state.done.keys().map(String::as_str).collect(),
        };
        Self::refresh(dir, state, kit, &stale)
    }

    /// Writes the generated files `stale` names that differ from `state`.
    pub(crate) fn refresh(
        dir: &StateDir,
        state: &State,
        kit: &dyn MemoryKit,
        stale: &Stale,
    ) -> Result<()> {
        let memory = dir.memory();
        let mut files = Vec::new();
        if stale.index {
            files.push((memory.join(INDEX), kit.index(state)));
        }
        if stale.in_flight {
            files.push((
                memory.join(GENERATED_DIR).join("in-flight.md"),
                kit.in_flight(&state.rexomp_tabs),
            ));
        }
        for week in &stale.weeks {
            if let Some(lines) = state.done.get(*week) {
                files.push((
                    memory
                        .join(GENERATED_DIR)
                        .join("done")
                        .join(format!("{week}.md")),
                    kit.done_week(week, lines),
                ));
            }
        }
        for (file, content) in files {
            if fs::read_to_string(&file).ok().as_deref() != Some(content.as_str()) {
                Self::write(dir, &file, &content)?;
            }
        }
        Ok(())
    }

    /// Saved versions of `path`, oldest first.
    pub fn history(dir: &StateDir, path: &str) -> Result<Vec<Version>> {
        let versions_dir = dir.memory().join(HISTORY).join(path);
        let entries = match fs::read_dir(&versions_dir) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            other => other.at(&versions_dir)?,
        };
        let mut versions = Vec::new();
        for entry in entries {
            let entry = entry.at(&versions_dir)?;
            let name = entry.file_name();
            let Some((stamp, rev)) = name
                .to_str()
                .and_then(|name| name.strip_suffix(".md"))
                .and_then(|stem| stem.split_once('-'))
            else {
                continue;
            };
            versions.push(Version {
                stamp: stamp.to_owned(),
                rev: rev.to_owned(),
                file: entry.path(),
            });
        }
        versions.sort_by(|a, b| a.stamp.cmp(&b.stamp));
        Ok(versions)
    }

    /// Keeps a queued write that lost its merge at `.conflicts/<path>.<op-id>.md` and asks the
    /// masters to reconcile it through the inbox. Both files are create-only, so a retry is a no-op.
    pub(crate) fn keep_conflict(dir: &StateDir, id: OpId, conflict: &MemoryConflict) -> Result<()> {
        let relative = format!("{CONFLICTS}/{}.{id}.md", conflict.path);
        let file = dir.memory().join(&relative);
        Self::create_dir(file.parent().unwrap_or(&dir.memory()))?;
        Self::create_new(dir, &file, conflict.content.as_bytes())?;
        let message = InboxMessage {
            id: id.to_string(),
            kind: MessageKind::Proposal,
            from: "core".to_owned(),
            text: format!(
                "Memory conflict on {path}: a queued write could not be merged with a concurrent \
                 change. The current file is kept; the queued version is in {relative}. Reconcile \
                 them with `rexomp memory get {path}` and `rexomp memory put {path} --base <rev>`.",
                path = conflict.path
            ),
            reference: Some(relative),
        };
        Inbox::post(dir, &message)?;
        Ok(())
    }

    fn save_version(
        dir: &StateDir,
        path: &str,
        content: &str,
        kit: &dyn MemoryKit,
        clock: &dyn Clock,
    ) -> Result<()> {
        let rev = kit.rev(content);
        let versions = Self::history(dir, path)?;
        // A replay after a crash may save the same version again.
        if versions.last().is_some_and(|last| last.rev == rev) {
            return Ok(());
        }
        // Names sort as time: never at or before the previous version, even within one ms.
        let after_last = versions
            .last()
            .and_then(|last| Utc::parse_stamp(&last.stamp))
            .map_or(0, |ms| ms + 1);
        let stamp = Utc::from_millis(clock.millis().max(after_last)).stamp();
        let file = dir
            .memory()
            .join(HISTORY)
            .join(path)
            .join(format!("{stamp}-{rev}.md"));
        Self::write(dir, &file, content)?;
        let excess = (versions.len() + 1).saturating_sub(HISTORY_KEPT);
        for old in versions.into_iter().take(excess) {
            let _ = fs::remove_file(old.file);
        }
        Ok(())
    }

    fn write(dir: &StateDir, file: &Path, content: &str) -> Result<()> {
        if let Some(parent) = file.parent() {
            Self::create_dir(parent)?;
        }
        Atomic::write(&dir.tmp(), file, content.as_bytes()).at(file)
    }

    fn create_new(dir: &StateDir, file: &Path, bytes: &[u8]) -> Result<()> {
        match Atomic::create_new(&dir.tmp(), file, bytes) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            other => other.at(file),
        }
    }

    fn create_dir(path: &Path) -> Result<()> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .at(path)
    }
}

#[cfg(test)]
mod tests {
    use rexomp_domain::ids::OpId;
    use rexomp_domain::memory::MemoryConflict;

    use super::MemoryFiles;
    use crate::inbox::{Inbox, InboxTarget};
    use crate::paths::StateDir;

    #[test]
    fn a_retried_conflict_does_not_ping_again_once_delivered() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        let id = OpId::next(1, 2, None);
        let conflict = MemoryConflict {
            path: "decisions/a.md".to_owned(),
            content: "queued".to_owned(),
        };
        MemoryFiles::keep_conflict(&dir, id, &conflict).unwrap();
        let ping = id.to_string();
        let masters = InboxTarget::Masters;
        Inbox::claim_in(&dir, &masters, "m1", &ping)
            .unwrap()
            .unwrap();
        Inbox::done_in(&dir, &masters, "m1", &ping).unwrap();
        MemoryFiles::keep_conflict(&dir, id, &conflict).unwrap();
        assert!(Inbox::pending(&dir).unwrap().is_empty());
    }
}
