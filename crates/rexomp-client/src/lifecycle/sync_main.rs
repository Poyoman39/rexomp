//! `sync-main` (§8.4, E-W8): fetch, then fast-forward the main checkout only when it sits on the
//! default branch and is clean. Never stash, reset or merge.

use rexomp_domain::ports::FetchOutcome;
use rexomp_store::atomic::Atomic;
use serde::Serialize;

use super::{Console, Ctx, Failure};

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct SyncReport {
    pub at: u64,
    pub result: &'static str,
    pub reason: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

pub struct SyncMainCommand;

impl SyncMainCommand {
    pub fn run(ctx: &Ctx<'_>, console: &mut dyn Console) -> Result<SyncReport, Failure> {
        let report = Self::sync(ctx);
        let path = ctx.dir.path().join("sync-main.json");
        ctx.dir.create()?;
        let bytes =
            serde_json::to_vec_pretty(&report).map_err(|e| Failure::new(1, e.to_string()))?;
        Atomic::write(&ctx.dir.tmp(), &path, &bytes).map_err(|e| Failure::new(1, e.to_string()))?;
        let short = |sha: &Option<String>| {
            sha.as_deref()
                .map_or("-", |sha| &sha[..sha.len().min(8)])
                .to_owned()
        };
        console.out(&format!(
            "sync-main: {} ({}) {}..{}",
            report.result,
            report.reason,
            short(&report.old),
            short(&report.new)
        ));
        Ok(report)
    }

    fn sync(ctx: &Ctx<'_>) -> SyncReport {
        let at = ctx.now();
        let report = |result, reason: String, old, new| SyncReport {
            at,
            result,
            reason,
            old,
            new,
        };
        if ctx.git.fetch(&ctx.root, "", true) == FetchOutcome::Stale {
            return report("failed", "fetch failed".to_owned(), None, None);
        }
        let base = match ctx.git.default_base(&ctx.root) {
            Ok(base) => base,
            Err(error) => return report("failed", error.to_string(), None, None),
        };
        let default = base.strip_prefix("origin/").unwrap_or(&base).to_owned();
        let status = match ctx.git.status(&ctx.root) {
            Ok(status) => status,
            Err(error) => return report("failed", error.to_string(), None, None),
        };
        let old = ctx.git.rev(&ctx.root, "HEAD").ok().flatten();
        match status.branch.as_deref() {
            Some(branch) if branch == default => {}
            other => {
                let on = other.unwrap_or("a detached HEAD");
                return report(
                    "skipped",
                    format!("on {on}, not {default}"),
                    old.clone(),
                    old,
                );
            }
        }
        if !status.clean() {
            return report("skipped", "dirty".to_owned(), old.clone(), old);
        }
        if base == default {
            return report("skipped", "no remote".to_owned(), old.clone(), old);
        }
        match ctx.git.fast_forward(&ctx.root, &base) {
            Ok(()) => {
                let new = ctx.git.rev(&ctx.root, "HEAD").ok().flatten();
                let reason = if new == old {
                    "up to date"
                } else {
                    "fast-forwarded"
                };
                report("ok", reason.to_owned(), old, new)
            }
            Err(_) => report(
                "skipped",
                format!("no fast-forward to {base}"),
                old.clone(),
                old,
            ),
        }
    }
}
