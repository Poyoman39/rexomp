//! `wrap` (§8, E-W4…E-W6): refusals before the point of no return change nothing; once every
//! check passed, `WrapCommitted` is the point of no return; after it every step, the worktree's
//! removal included, is best effort, recorded, and resumed by any later `wrap --slug`, from any
//! directory.

use std::fs;
use std::path::{Path, PathBuf};

use rexomp_domain::calendar::Utc;
use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::ops::Op;
use rexomp_domain::ports::{PortResult, Pr};
use rexomp_domain::state::{RexompTab, RexompTabStatus};
use rexomp_domain::wrap::{Wrap, WrapRefusal, WrapResult, WrapStep};
use rexomp_exec::Detached;
use rexomp_memory::format::Summary;
use rexomp_store::inbox::Inbox;

use super::init::InitFiles;
use super::{Console, Ctx, Failure, exists, rexomp_tab_json};
use rexomp_plugin::manifest::Hook;

pub struct WrapArgs<'a> {
    pub result: Option<WrapResult>,
    /// Finish the wrap of this rexompTab from anywhere, e.g. the main checkout.
    pub slug: Option<&'a str>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum WrapOutcome {
    Wrapped,
    /// Past the point of no return, but these steps failed; a later wrap resumes them.
    Partial(Vec<WrapStep>),
    /// Tests only: stopped before this step, as if the process died.
    Interrupted(WrapStep),
}

impl WrapOutcome {
    pub fn code(&self) -> u8 {
        match self {
            WrapOutcome::Wrapped => 0,
            WrapOutcome::Partial(_) | WrapOutcome::Interrupted(_) => 3,
        }
    }
}

pub struct WrapCommand;

impl WrapCommand {
    pub fn run(
        ctx: &Ctx<'_>,
        args: &WrapArgs<'_>,
        console: &mut dyn Console,
    ) -> Result<WrapOutcome, Failure> {
        Self::run_until(ctx, args, console, &mut |_| true)
    }

    /// `proceed` is asked before each step after the point of no return; `false` stops there.
    pub fn run_until(
        ctx: &Ctx<'_>,
        args: &WrapArgs<'_>,
        console: &mut dyn Console,
        proceed: &mut dyn FnMut(WrapStep) -> bool,
    ) -> Result<WrapOutcome, Failure> {
        let refuse = |refusal: WrapRefusal| Failure::new(refusal.code, refusal.to_string());
        let slug = match (args.slug, ctx.env.slug.as_deref()) {
            (Some(slug), _) => slug.to_owned(),
            (None, Some(slug)) if ctx.env.role.as_deref() == Some("rexomp_tab") => slug.to_owned(),
            _ => {
                return Err(refuse(WrapRefusal::new(
                    "role",
                    1,
                    "wrap runs in a rexompTab's pane; from elsewhere pass --slug",
                )));
            }
        };
        let state = ctx.state()?;
        let rexomp_tab = ctx.rexomp_tab(&state, &slug)?;
        let committed = rexomp_tab
            .wrap
            .as_ref()
            .filter(|wrap| wrap.committed_at.is_some());
        let (result, pr) = match (rexomp_tab.status, committed) {
            (_, Some(wrap)) if !Wrap::pending(&wrap.steps_done).is_empty() => {
                console.out(&format!("resuming the wrap of {slug} ({})", wrap.result));
                (wrap.result, None)
            }
            (RexompTabStatus::Active, None) => {
                Self::before_ponr(ctx, &rexomp_tab, args.result, console)?
            }
            _ => {
                return Err(Failure::new(
                    1,
                    format!("rexompTab {slug} is already wrapped"),
                ));
            }
        };
        Self::after_ponr(ctx, &slug, result, pr, console, proceed)
    }

    /// §8.2: every check, then the point of no return. Returns the result and gh's PR, if known.
    fn before_ponr(
        ctx: &Ctx<'_>,
        rexomp_tab: &RexompTab,
        result: Option<WrapResult>,
        console: &mut dyn Console,
    ) -> Result<(WrapResult, Option<Pr>), Failure> {
        let refuse = |refusal: WrapRefusal| Failure::new(refusal.code, refusal.to_string());
        let slug = &rexomp_tab.slug;
        let stored = rexomp_tab.wrap.as_ref().map(|wrap| wrap.result);
        let result = result.or(stored).ok_or_else(|| {
            refuse(WrapRefusal::new(
                "result",
                1,
                "pass --result success|cancelled|error",
            ))
        })?;

        let summary_path = format!("summaries/{slug}.md");
        let state = ctx.state()?;
        let Some(text) = state.memory.get(&summary_path) else {
            return Err(refuse(WrapRefusal::new(
                "summary",
                1,
                format!(
                    "write {summary_path} first: `rexomp memory put {summary_path} --base none`"
                ),
            )));
        };
        let summary = Summary::validate(text).map_err(|errors| {
            refuse(WrapRefusal::new(
                "summary",
                1,
                format!("{summary_path}: {}", errors.join("; ")),
            ))
        })?;
        if summary.result != result {
            return Err(refuse(WrapRefusal::new(
                "summary",
                1,
                format!(
                    "{summary_path} says Result: {}, not {result}",
                    summary.result
                ),
            )));
        }
        if summary.omp_session.is_none() {
            console.warn(&format!(
                "rexomp: {summary_path} has no `omp session:` line"
            ));
        }

        let pr: PortResult<Option<Pr>> = if result == WrapResult::Success {
            ctx.gh.pr_for_branch(&ctx.root, &rexomp_tab.branch)
        } else {
            Ok(None)
        };
        if let Some(warning) = Wrap::check_pr(result, &pr).map_err(refuse)? {
            console.warn(&format!("rexomp: {warning}"));
        }

        let worktree = PathBuf::from(&rexomp_tab.worktree);
        // Without `.git`, a worktree git half removed is no longer one: it counts as gone.
        let present = exists(&worktree) && exists(&worktree.join(".git"));
        let unpushed = if present {
            let status = ctx.git.status(&worktree)?;
            if !status.clean() {
                let mut listing: Vec<String> = status
                    .changes
                    .iter()
                    .map(|change| format!("{}{} {}", change.code[0], change.code[1], change.path))
                    .collect();
                listing.extend(status.conflicted.iter().map(|path| format!("UU {path}")));
                listing.extend(status.untracked.iter().map(|path| format!("?? {path}")));
                return Err(refuse(WrapRefusal::new(
                    "status",
                    2,
                    format!(
                        "uncommitted changes in {}:\n{}",
                        worktree.display(),
                        listing.join("\n")
                    ),
                )));
            }
            ctx.git
                .unpushed(&worktree, "HEAD", Some(&rexomp_tab.base))?
        } else {
            console.out(&format!(
                "{} is already gone; finishing the interrupted wrap",
                worktree.display()
            ));
            if ctx.git.branch_exists(&ctx.root, &rexomp_tab.branch)? {
                ctx.git
                    .unpushed(&ctx.root, &rexomp_tab.branch, Some(&rexomp_tab.base))?
            } else {
                Vec::new()
            }
        };
        let known = pr.as_ref().ok().cloned();
        Wrap::check_unpushed(&unpushed, || match &known {
            Some(pr) => Ok(pr
                .as_ref()
                .is_some_and(|pr| pr.state == rexomp_domain::ports::PrState::Merged)),
            None => Wrap::merged(ctx.gh.pr_for_branch(&ctx.root, &rexomp_tab.branch)),
        })
        .map_err(refuse)?;

        // §16.4: after every built-in check, before anything changes.
        let mut payload = rexomp_tab_json(rexomp_tab);
        payload["result"] = serde_json::json!(result);
        payload["summary"] = serde_json::json!(text);
        if let Some((plugin, reason, guide)) = ctx.hooks(Hook::PreWrap, &payload, console).veto {
            let guide = guide.map(|g| format!("\n{g}")).unwrap_or_default();
            return Err(Failure::new(
                2,
                format!("wrap refused by {plugin}: {reason}{guide}; nothing changed, no ping sent"),
            ));
        }

        ctx.queue(Op::WrapStarted {
            slug: slug.clone(),
            result,
            at: ctx.now(),
        })?;
        for pane in state
            .panes
            .iter()
            .filter(|pane| Some(&pane.anchor) == rexomp_tab.block.as_ref())
        {
            let _ = ctx.rex.block_close(&pane.block);
        }
        ctx.queue(Op::WrapCommitted {
            slug: slug.clone(),
            result,
            at: ctx.now(),
        })?;
        Ok((result, pr.ok().flatten()))
    }

    fn after_ponr(
        ctx: &Ctx<'_>,
        slug: &str,
        result: WrapResult,
        pr: Option<Pr>,
        console: &mut dyn Console,
        proceed: &mut dyn FnMut(WrapStep) -> bool,
    ) -> Result<WrapOutcome, Failure> {
        let state = ctx.state()?;
        let rexomp_tab = ctx.rexomp_tab(&state, slug)?;
        let done = rexomp_tab
            .wrap
            .as_ref()
            .map(|wrap| wrap.steps_done.clone())
            .unwrap_or_default();
        let committed_at = rexomp_tab
            .wrap
            .as_ref()
            .and_then(|wrap| wrap.committed_at)
            .unwrap_or_else(|| ctx.now());
        let mut failed = Vec::new();
        for step in Wrap::pending(&done) {
            if !proceed(step) {
                return Ok(WrapOutcome::Interrupted(step));
            }
            match Self::step(ctx, &rexomp_tab, step, result, pr.as_ref(), committed_at) {
                Ok(()) => ctx.queue(Op::WrapStepDone {
                    slug: slug.to_owned(),
                    step,
                })?,
                Err(error) => {
                    console.warn(&format!(
                        "rexomp: wrap step failed: {}: {error} (continuing)",
                        step.name()
                    ));
                    failed.push(step);
                }
            }
        }
        let outcome = if failed.is_empty() {
            console.out(&format!("wrapped {slug} ({result})"));
            WrapOutcome::Wrapped
        } else {
            let names: Vec<&str> = failed.iter().map(|step| step.name()).collect();
            console.out(&format!(
                "wrapped {slug} ({result}), but these steps failed: {}; run `rexomp wrap --slug {slug}` to retry them",
                names.join(", ")
            ));
            WrapOutcome::Partial(failed)
        };
        // Last, since it may end this very process: the rexompTab's own tab.
        if let Some(block) = rexomp_tab.block.as_deref() {
            let _ = ctx.rex.block_close(block);
        }
        Ok(outcome)
    }

    fn step(
        ctx: &Ctx<'_>,
        rexomp_tab: &RexompTab,
        step: WrapStep,
        result: WrapResult,
        pr: Option<&Pr>,
        committed_at: u64,
    ) -> Result<(), Failure> {
        let slug = &rexomp_tab.slug;
        match step {
            WrapStep::Worktree => {
                let worktree = PathBuf::from(&rexomp_tab.worktree);
                if exists(&worktree) {
                    Self::guard(&ctx.root, &worktree)?;
                    Self::trash(ctx, &worktree, slug)?;
                }
            }
            // Only what git no longer knows as a worktree: a full one goes through `Worktree`.
            WrapStep::Leftovers => {
                let worktree = PathBuf::from(&rexomp_tab.worktree);
                if exists(&worktree) && !exists(&worktree.join(".git")) {
                    Self::guard(&ctx.root, &worktree)?;
                    fs::remove_dir_all(&worktree)
                        .map_err(|e| Failure::new(1, format!("{}: {e}", worktree.display())))?;
                }
                ctx.git.worktree_prune(&ctx.root)?;
            }
            // A branch that existed before spawn is the user's (or a colleague's): kept.
            WrapStep::Branch if rexomp_tab.branch_preexisting => {}
            WrapStep::Branch => {
                if ctx.git.branch_exists(&ctx.root, &rexomp_tab.branch)? {
                    ctx.git.branch_delete(&ctx.root, &rexomp_tab.branch)?;
                }
            }
            WrapStep::Cleanup => {
                InitFiles::new(ctx, slug)
                    .remove()
                    .map_err(|e| Failure::new(1, e.to_string()))?;
                let state = ctx.state()?;
                for pane in state
                    .panes
                    .iter()
                    .filter(|pane| Some(&pane.anchor) == rexomp_tab.block.as_ref())
                {
                    ctx.queue(Op::PaneClosed {
                        pane_id: pane.pane_id.clone(),
                    })?;
                }
                let brief = format!("briefs/{slug}.md");
                let archived = format!("summaries/archive/{slug}.brief.md");
                if state.memory.contains_key(&brief) && !state.memory.contains_key(&archived) {
                    ctx.queue(Op::MemoryMoved {
                        from: brief,
                        to: archived,
                    })?;
                }
            }
            WrapStep::Registry => ctx.queue(Op::RexompTabWrapped {
                slug: slug.clone(),
                result,
                at: committed_at,
            })?,
            WrapStep::DoneLog => {
                let utc = Utc::from_millis(committed_at);
                let date = format!("{:04}-{:02}-{:02}", utc.year, utc.month, utc.day);
                ctx.queue(Op::DoneLogged {
                    week: Utc::iso_week(committed_at),
                    slug: slug.clone(),
                    line: Wrap::done_line(
                        &date,
                        slug,
                        &rexomp_tab.kind,
                        &rexomp_tab.title,
                        result,
                        pr.map(|pr| pr.number),
                    ),
                })?;
            }
            WrapStep::Ping => Self::ping(ctx, rexomp_tab, result, committed_at)?,
            WrapStep::Hooks => {
                let mut payload = rexomp_tab_json(rexomp_tab);
                payload["result"] = serde_json::json!(result);
                let report = ctx.plugins.hooks(Hook::PostWrap, &payload);
                if !report.failed.is_empty() {
                    return Err(Failure::new(1, report.failed.join("; ")));
                }
            }
            WrapStep::SyncMain => {
                ctx.dir.create()?;
                let log = ctx.dir.logs().join("sync-main.log");
                let envs: Vec<(&str, &std::ffi::OsStr)> =
                    vec![("REXOMP_STATE", ctx.dir.path().as_os_str())];
                Detached::spawn(&ctx.env.bin, ["sync-main"], &envs, &ctx.root, &log)
                    .map_err(|e| Failure::new(1, format!("starting sync-main: {e}")))?;
            }
        }
        Ok(())
    }

    /// §8.3 step 1: only the recorded worktree, never the main checkout or anything holding it.
    fn guard(root: &Path, worktree: &Path) -> Result<(), Failure> {
        let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        let (root, worktree) = (real(root), real(worktree));
        let shallow = worktree.components().count() < 3;
        if worktree == root || root.starts_with(&worktree) || shallow || worktree.parent().is_none()
        {
            return Err(Failure::new(
                1,
                format!("refusing to remove {}", worktree.display()),
            ));
        }
        Ok(())
    }

    /// Moves the worktree to `<parent>/.rexomp-trash/<slug>-<millis>` (one rename on the same
    /// filesystem, so it cannot hang), prunes it from git, and deletes it in the background.
    fn trash(ctx: &Ctx<'_>, worktree: &Path, slug: &str) -> Result<(), Failure> {
        let failed =
            |path: &Path, e: std::io::Error| Failure::new(1, format!("{}: {e}", path.display()));
        let bin = worktree.with_file_name(".rexomp-trash");
        fs::create_dir_all(&bin).map_err(|e| failed(&bin, e))?;
        let trash = bin.join(format!("{slug}-{}", ctx.now()));
        fs::rename(worktree, &trash).map_err(|e| failed(worktree, e))?;
        ctx.git.worktree_prune(&ctx.root)?;
        ctx.dir.create()?;
        let log = ctx.dir.logs().join("trash.log");
        Detached::spawn(
            Path::new("/bin/rm"),
            [std::ffi::OsStr::new("-rf"), trash.as_os_str()],
            &[],
            &ctx.root,
            &log,
        )
        .map_err(|e| Failure::new(1, format!("deleting {}: {e}", trash.display())))?;
        Ok(())
    }

    /// The wrap ping (§6.4): a create-only inbox message with an id fixed by the wrap, so a
    /// resumed run never posts it twice, even after a master claimed it.
    fn ping(
        ctx: &Ctx<'_>,
        rexomp_tab: &RexompTab,
        result: WrapResult,
        committed_at: u64,
    ) -> Result<(), Failure> {
        let random = rexomp_tab
            .slug
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325u128, |hash, byte| {
                (hash ^ u128::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
        let id = OpId::next(committed_at, random, None).to_string();
        let message = InboxMessage {
            id,
            kind: MessageKind::Wrap,
            from: rexomp_tab.slug.clone(),
            text: format!(
                "{} wrapped ({result}): [{}] {}",
                rexomp_tab.slug, rexomp_tab.kind, rexomp_tab.title
            ),
            reference: Some(format!("summaries/{}.md", rexomp_tab.slug)),
        };
        Inbox::post(ctx.dir, &message)?;
        Ok(())
    }
}
