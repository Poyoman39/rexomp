//! `ls` (§9, E-W9): the registry from the overlay, pane liveness from Rex, PRs from the cache.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use rexomp_domain::ports::Pr;
use rexomp_domain::state::RexompTabStatus;
use rexomp_exec::Detached;
use rexomp_exec::atomic::Atomic;
use rexomp_store::paths::StateDir;

use super::{Console, Ctx, Failure, TabFiles};

/// `cache/pr.json`: branch → PR, refreshed in the background.
pub struct PrCache;

impl PrCache {
    pub const MAX_AGE_MS: u64 = 60_000;

    pub fn path(dir: &StateDir) -> PathBuf {
        dir.path().join("cache").join("pr.json")
    }

    pub fn read(dir: &StateDir) -> (BTreeMap<String, Option<Pr>>, Option<u64>) {
        let path = Self::path(dir);
        let Some(entries) = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        else {
            return (BTreeMap::new(), None);
        };
        let age = fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.elapsed().ok())
            .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
        (entries, age)
    }

    pub fn read_or_refresh(
        dir: &StateDir,
        bin: &Path,
        root: &Path,
    ) -> BTreeMap<String, Option<Pr>> {
        let (prs, age) = Self::read(dir);
        if age.is_none_or(|age| age > Self::MAX_AGE_MS) && dir.create().is_ok() {
            let _ = Detached::spawn(
                bin,
                ["_pr-refresh"],
                &[("REXOMP_STATE", dir.path().as_os_str())],
                root,
                &dir.logs().join("pr-refresh.log"),
            );
        }
        prs
    }

    pub fn write(dir: &StateDir, entries: &BTreeMap<String, Option<Pr>>) -> Result<(), Failure> {
        let path = Self::path(dir);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| Failure::new(1, e.to_string()))?;
        }
        let bytes =
            serde_json::to_vec_pretty(entries).map_err(|e| Failure::new(1, e.to_string()))?;
        Atomic::write(&dir.tmp(), &path, &bytes).map_err(|e| Failure::new(1, e.to_string()))
    }

    /// Held by the running `_pr-refresh` for its whole run: `None` while another one runs.
    pub fn refresh_lock(dir: &StateDir) -> io::Result<Option<File>> {
        let path = dir.path().join("locks").join("pr-refresh.lock");
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(error)) => Err(error),
        }
    }
}

pub struct LsCommand;

impl LsCommand {
    pub fn run(
        ctx: &Ctx<'_>,
        prs: &BTreeMap<String, Option<Pr>>,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        let state = ctx.state()?;
        let worktrees = ctx.git.worktrees(&ctx.root).unwrap_or_default();
        let sessions: BTreeSet<&String> = state
            .rexomp_tabs
            .iter()
            .filter(|w| w.status != RexompTabStatus::Wrapped)
            .filter_map(|w| w.rex_session.as_ref())
            .collect();
        let mut live: BTreeMap<&String, Option<BTreeSet<String>>> = BTreeMap::new();
        for session in sessions {
            let blocks = ctx
                .rex
                .block_ls(session)
                .ok()
                .map(|blocks| blocks.into_iter().map(|block| block.block_id).collect());
            live.insert(session, blocks);
        }
        let mut rows =
            vec![["SLUG", "NAME", "BRANCH", "STATUS", "PANE", "PR", "WORKTREE"].map(str::to_owned)];
        // Children right under their parent; a child whose parent is gone stays at the top.
        let known = |slug: &str| state.rexomp_tabs.iter().any(|tab| tab.slug == slug);
        let ordered = state
            .rexomp_tabs
            .iter()
            .filter(|tab| !tab.parent.as_deref().is_some_and(known))
            .flat_map(|top| {
                std::iter::once((top, false))
                    .chain(state.children(&top.slug).map(|child| (child, true)))
            });
        for (rexomp_tab, child) in ordered {
            let pane = match (
                &rexomp_tab.block,
                rexomp_tab.rex_session.as_ref().and_then(|s| live.get(s)),
            ) {
                (_, _) if rexomp_tab.status == RexompTabStatus::Wrapped => "-".to_owned(),
                (Some(block), Some(Some(blocks))) if blocks.contains(block) => "alive".to_owned(),
                (Some(_), Some(Some(_))) | (None, _) => "closed".to_owned(),
                _ => "?".to_owned(),
            };
            let status = match rexomp_tab.status {
                RexompTabStatus::Active => "active",
                RexompTabStatus::Wrapping => "wrapping",
                RexompTabStatus::Wrapped => "wrapped",
            };
            rows.push([
                if child {
                    format!("  {}", rexomp_tab.slug)
                } else {
                    rexomp_tab.slug.clone()
                },
                TabFiles::label(
                    &rexomp_tab.kind,
                    &rexomp_tab.title,
                    rexomp_tab.parent.is_some(),
                    None,
                ),
                if rexomp_tab.in_place {
                    "-".to_owned()
                } else {
                    rexomp_tab.current_branch(&worktrees).to_owned()
                },
                status.to_owned(),
                pane,
                prs.get(rexomp_tab.current_branch(&worktrees))
                    .filter(|_| !rexomp_tab.in_place)
                    .and_then(Option::as_ref)
                    .map_or_else(|| "-".to_owned(), Pr::label),
                if rexomp_tab.in_place {
                    "(main checkout)".to_owned()
                } else {
                    rexomp_tab.worktree.clone()
                },
            ]);
        }
        let widths: Vec<usize> = (0..7)
            .map(|column| {
                rows.iter()
                    .map(|row| row[column].chars().count())
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        for row in rows {
            let line: Vec<String> = row
                .iter()
                .zip(&widths)
                .map(|(cell, width)| format!("{cell:<width$}"))
                .collect();
            console.out(line.join("  ").trim_end());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use rexomp_domain::checks::Checks;
    use rexomp_domain::ports::PrState;

    use super::*;

    #[test]
    fn one_pr_refresh_runs_at_a_time() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("state"));
        let running = PrCache::refresh_lock(&dir).unwrap();
        assert!(running.is_some());
        assert!(PrCache::refresh_lock(&dir).unwrap().is_none());
        drop(running);
        assert!(PrCache::refresh_lock(&dir).unwrap().is_some());
    }

    #[test]
    fn a_cache_in_the_old_string_format_is_empty_and_stale() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("state"));
        let path = PrCache::path(&dir);
        dir.create().unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r##"{"feat/x": "#12 OPEN"}"##).unwrap();
        assert_eq!(PrCache::read(&dir), (BTreeMap::new(), None));
        let prs = BTreeMap::from([(
            "feat/x".to_owned(),
            Some(Pr {
                number: 12,
                state: PrState::Open,
                url: String::new(),
                title: String::new(),
                head: String::new(),
                is_draft: true,
                review_decision: "APPROVED".to_owned(),
                updated_at: String::new(),
                checks: Checks {
                    passed: 1,
                    failed: 0,
                    total: 2,
                },
            }),
        )]);
        PrCache::write(&dir, &prs).unwrap();
        let (read, age) = PrCache::read(&dir);
        assert_eq!(read, prs);
        assert!(age.is_some());
        assert_eq!(
            read["feat/x"].as_ref().map(Pr::label).as_deref(),
            Some("#12 OPEN")
        );
    }
}
