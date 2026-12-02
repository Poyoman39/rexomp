//! `ls` (§9, E-W9): the registry from the overlay, pane liveness from Rex, PRs from the cache.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use rexomp_domain::naming::Naming;
use rexomp_domain::state::RexompTabStatus;
use rexomp_store::atomic::Atomic;
use rexomp_store::paths::StateDir;

use super::{Console, Ctx, Failure};

/// `cache/pr.json`: branch → `#N STATE`, refreshed in the background so `ls` never waits on gh.
pub struct PrCache;

impl PrCache {
    pub const MAX_AGE_MS: u64 = 60_000;

    pub fn path(dir: &StateDir) -> PathBuf {
        dir.path().join("cache").join("pr.json")
    }

    pub fn read(dir: &StateDir) -> (BTreeMap<String, String>, Option<u64>) {
        let path = Self::path(dir);
        let entries = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let age = fs::metadata(&path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.elapsed().ok())
            .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
        (entries, age)
    }

    pub fn write(dir: &StateDir, entries: &BTreeMap<String, String>) -> Result<(), Failure> {
        let path = Self::path(dir);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| Failure::new(1, e.to_string()))?;
        }
        let bytes =
            serde_json::to_vec_pretty(entries).map_err(|e| Failure::new(1, e.to_string()))?;
        Atomic::write(&dir.tmp(), &path, &bytes).map_err(|e| Failure::new(1, e.to_string()))
    }
}

pub struct LsCommand;

impl LsCommand {
    pub fn run(
        ctx: &Ctx<'_>,
        prs: &BTreeMap<String, String>,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        let state = ctx.state()?;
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
        for rexomp_tab in &state.rexomp_tabs {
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
                rexomp_tab.slug.clone(),
                Naming::tab(&rexomp_tab.kind, &rexomp_tab.title),
                rexomp_tab.branch.clone(),
                status.to_owned(),
                pane,
                prs.get(&rexomp_tab.branch)
                    .cloned()
                    .unwrap_or_else(|| "-".to_owned()),
                rexomp_tab.worktree.clone(),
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
