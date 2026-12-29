//! `wrap` (§8, E-W4…E-W6): refusals before the point of no return change nothing; once every
//! check passed, `WrapCommitted` is the point of no return; after it every step, the worktree's
//! removal included, is best effort, recorded, and resumed by any later `wrap --slug`, from any
//! directory.

use std::fs;
use std::path::{Path, PathBuf};

use rexomp_domain::calendar::Utc;
use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::naming::ROLE_REXOMP_TAB;
use rexomp_domain::ops::Op;
use rexomp_domain::ports::{PortResult, Pr};
use rexomp_domain::state::{RexompTab, RexompTabStatus, State};
use rexomp_domain::wrap::{Wrap, WrapRefusal, WrapResult, WrapStep};
use rexomp_exec::Detached;
use rexomp_memory::format::Summary;
use rexomp_store::inbox::Inbox;

use super::init::InitFiles;
use super::{Console, Ctx, Failure, TabFiles, exists, format_date, hash_bytes, rexomp_tab_json};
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
            (None, Some(slug)) if ctx.env.role.as_deref() == Some(ROLE_REXOMP_TAB) => {
                slug.to_owned()
            }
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
        match (rexomp_tab.status, committed) {
            (_, Some(wrap)) if !Wrap::pending(&wrap.steps_done).is_empty() => {
                console.out(&format!("resuming the wrap of {slug} ({})", wrap.result));
                Self::after_ponr(ctx, &slug, wrap.result, None, console, proceed)
            }
            (RexompTabStatus::Active, None) if state.active_children(&slug).next().is_some() => {
                Self::cascade(ctx, &state, &rexomp_tab, args.result, console, proceed)
            }
            (RexompTabStatus::Active, None) => {
                let (result, pr) =
                    Self::check(ctx, &state, &rexomp_tab, args.result, None, console)?;
                Self::commit(ctx, &state, &rexomp_tab, result)?;
                Self::after_ponr(ctx, &slug, result, pr, console, proceed)
            }
            _ => Err(Failure::new(
                1,
                format!("rexompTab {slug} is already wrapped"),
            )),
        }
    }

    /// §7.7: a parent wraps with its active children. Every check of the batch runs first and
    /// one refusal lists every problem and changes nothing; then each child wraps (cancelled,
    /// with a generated summary, when it has none), then the parent.
    fn cascade(
        ctx: &Ctx<'_>,
        state: &State,
        parent: &RexompTab,
        result: Option<WrapResult>,
        console: &mut dyn Console,
        proceed: &mut dyn FnMut(WrapStep) -> bool,
    ) -> Result<WrapOutcome, Failure> {
        let generated = Wrap::cascade_summary(&parent.slug);
        let mut problems = Vec::new();
        let mut code = 1;
        let mut batch = Vec::new();
        for child in state.active_children(&parent.slug) {
            let committed = child
                .wrap
                .as_ref()
                .filter(|wrap| wrap.committed_at.is_some());
            if let Some(wrap) = committed {
                batch.push((child, wrap.result, None, false, true));
                continue;
            }
            let own = state.memory.get(&TabFiles::summary(child));
            let wanted = own
                .and_then(|own| Summary::validate(own).ok())
                .map_or(WrapResult::Cancelled, |own| own.result);
            let stand_in = own.is_none().then_some(generated.as_str());
            match Self::check(ctx, state, child, Some(wanted), stand_in, console) {
                Ok((result, pr)) => batch.push((child, result, pr, own.is_none(), false)),
                Err(failure) => {
                    code = code.max(failure.code);
                    problems.push(format!("{}: {}", child.slug, failure.message));
                }
            }
        }
        let checked = Self::check(ctx, state, parent, result, None, console);
        let (result, pr) = match checked {
            Ok(checked) if problems.is_empty() => checked,
            outcome => {
                if let Err(failure) = outcome {
                    code = code.max(failure.code);
                    problems.push(format!("{}: {}", parent.slug, failure.message));
                }
                return Err(Failure::new(
                    code,
                    format!(
                        "wrap of {} and its children refused; nothing changed, no ping sent:\n{}",
                        parent.slug,
                        problems.join("\n")
                    ),
                ));
            }
        };

        let mut failed = Vec::new();
        for (child, child_result, child_pr, without_summary, resumed) in batch {
            if without_summary {
                ctx.queue(Op::MemoryPut {
                    path: TabFiles::summary(child),
                    base: None,
                    content: generated.clone(),
                })?;
            }
            if !resumed {
                Self::commit(ctx, state, child, child_result)?;
            }
            match Self::after_ponr(ctx, &child.slug, child_result, child_pr, console, proceed)? {
                WrapOutcome::Wrapped => {}
                WrapOutcome::Partial(steps) => failed.extend(steps),
                interrupted @ WrapOutcome::Interrupted(_) => return Ok(interrupted),
            }
        }
        Self::commit(ctx, state, parent, result)?;
        Ok(
            match Self::after_ponr(ctx, &parent.slug, result, pr, console, proceed)? {
                WrapOutcome::Wrapped if failed.is_empty() => WrapOutcome::Wrapped,
                WrapOutcome::Wrapped => WrapOutcome::Partial(failed),
                WrapOutcome::Partial(steps) => {
                    failed.extend(steps);
                    WrapOutcome::Partial(failed)
                }
                interrupted @ WrapOutcome::Interrupted(_) => interrupted,
            },
        )
    }

    /// §8.2: every check, changing nothing. `summary` stands in for the stored one (a cascade's
    /// generated summary). Returns the result and gh's PR, if known.
    fn check(
        ctx: &Ctx<'_>,
        state: &State,
        rexomp_tab: &RexompTab,
        result: Option<WrapResult>,
        summary: Option<&str>,
        console: &mut dyn Console,
    ) -> Result<(WrapResult, Option<Pr>), Failure> {
        let refuse = |refusal: WrapRefusal| Failure::new(refusal.code, refusal.to_string());
        let subs: Vec<String> = state
            .running_subs_of_tab(&rexomp_tab.slug)
            .map(|sub| format!("{} ({})", sub.name, sub.id))
            .collect();
        if !subs.is_empty() {
            return Err(refuse(WrapRefusal::new(
                "subagents",
                2,
                format!(
                    "subagents still running: {}; wait for their pings, or stop them with `rexomp sub stop <id>`",
                    subs.join(", ")
                ),
            )));
        }
        let stored = rexomp_tab.wrap.as_ref().map(|wrap| wrap.result);
        let result = result.or(stored).ok_or_else(|| {
            refuse(WrapRefusal::new(
                "result",
                1,
                "pass --result success|cancelled|error",
            ))
        })?;

        let summary_path = TabFiles::summary(rexomp_tab);
        let Some(text) = summary.or(state.memory.get(&summary_path).map(String::as_str)) else {
            return Err(refuse(WrapRefusal::new(
                "summary",
                1,
                format!(
                    "write {summary_path} first: `rexomp memory put {summary_path} --base none`"
                ),
            )));
        };
        let parsed = Summary::validate(text).map_err(|errors| {
            refuse(WrapRefusal::new(
                "summary",
                1,
                format!("{summary_path}: {}", errors.join("; ")),
            ))
        })?;
        if parsed.result != result {
            return Err(refuse(WrapRefusal::new(
                "summary",
                1,
                format!(
                    "{summary_path} says Result: {}, not {result}",
                    parsed.result
                ),
            )));
        }
        if summary.is_none() && parsed.omp_session.is_none() {
            console.warn(&format!(
                "rexomp: {summary_path} has no `omp session:` line"
            ));
        }
        let children: Vec<&str> = state
            .children(&rexomp_tab.slug)
            .map(|child| child.slug.as_str())
            .collect();
        Wrap::check_children_cited(text, &children).map_err(refuse)?;
        // An in-place tab has no PR, worktree or branch; its checkout's git is the user's.
        let pr = if rexomp_tab.in_place {
            None
        } else {
            Self::check_git(ctx, rexomp_tab, result, console)?
        };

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
        Ok((result, pr))
    }

    /// §8.2 steps 4-5: the PR, then nothing uncommitted or unpushed. Returns gh's PR, if known.
    fn check_git(
        ctx: &Ctx<'_>,
        rexomp_tab: &RexompTab,
        result: WrapResult,
        console: &mut dyn Console,
    ) -> Result<Option<Pr>, Failure> {
        let refuse = |refusal: WrapRefusal| Failure::new(refusal.code, refusal.to_string());
        let worktrees = ctx.git.worktrees(&ctx.root).unwrap_or_default();
        let pr: PortResult<Option<Pr>> = if result == WrapResult::Success {
            ctx.gh
                .pr_for_branch(&ctx.root, rexomp_tab.current_branch(&worktrees))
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
            None => Wrap::merged(
                ctx.gh
                    .pr_for_branch(&ctx.root, rexomp_tab.current_branch(&worktrees)),
            ),
        })
        .map_err(refuse)?;
        Ok(pr.ok().flatten())
    }

    /// The point of no return: the result stored, the child panes closed, the wrap committed.
    fn commit(
        ctx: &Ctx<'_>,
        state: &State,
        rexomp_tab: &RexompTab,
        result: WrapResult,
    ) -> Result<(), Failure> {
        ctx.queue(Op::WrapStarted {
            slug: rexomp_tab.slug.clone(),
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
            slug: rexomp_tab.slug.clone(),
            result,
            at: ctx.now(),
        })?;
        Ok(())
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
            _ if rexomp_tab.in_place && step.needs_worktree() => {}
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
                let _ = fs::remove_file(TabFiles::prompt(ctx.dir, slug));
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
                let brief = TabFiles::brief(rexomp_tab);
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
                let date = format_date(committed_at);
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
                        &TabFiles::summary(rexomp_tab),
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
    /// resumed run never posts it twice, even after its reader claimed it. A child's goes to its
    /// parent's inbox (§7.7), also during its parent's cascade: one more message to a closing tab.
    fn ping(
        ctx: &Ctx<'_>,
        rexomp_tab: &RexompTab,
        result: WrapResult,
        committed_at: u64,
    ) -> Result<(), Failure> {
        let random = hash_bytes(0, rexomp_tab.slug.bytes());
        let id = OpId::next(committed_at, random, None).to_string();
        let message = InboxMessage {
            id,
            kind: MessageKind::Wrap,
            from: rexomp_tab.slug.clone(),
            text: format!(
                "{} wrapped ({result}): [{}] {}",
                rexomp_tab.slug, rexomp_tab.kind, rexomp_tab.title
            ),
            reference: Some(TabFiles::summary(rexomp_tab)),
        };
        Inbox::post_to(ctx.dir, &TabFiles::ping_target(rexomp_tab), &message)?;
        Ok(())
    }
}
