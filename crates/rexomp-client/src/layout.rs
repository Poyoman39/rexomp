//! Layout executor (§13.4–§13.5): applies the planner's ops through the Rex port and records
//! panes as intents. Every pane starts as `<bin> _pane <pane_id>`; its real command waits in its
//! spec file (§15.1), so reuse and first start are the same handoff.

#[cfg(test)]
mod tests;

use std::cell::OnceCell;
use std::fs::{self, File, OpenOptions};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rexomp_domain::layout::{Dir, Fit, Layout, LayoutOp, OpenReq, RexView};
use rexomp_domain::ops::Op;
use rexomp_domain::ports::{BlockSize, PortError, Terminal};
use rexomp_domain::state::{Pane, PaneKind, PaneState};
use rexomp_store::paths::StateDir;

use crate::lifecycle::{Ctx, Failure};
use crate::pane::{PaneFiles, PaneSpec};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum How {
    /// A new block.
    Opened,
    /// A done pane took the command over.
    Reused,
    /// The same key's pane still runs it.
    Running,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Opened {
    pub pane_id: String,
    pub block: String,
    pub how: How,
}

pub struct LayoutExec;

impl LayoutExec {
    const UNSHOWN: BlockSize = BlockSize {
        columns: 80,
        rows: 24,
    };
    /// The Rex app may resize a new split after rexomp's call returns: a new column's width is
    /// put back right after the open and once more this long after.
    pub const KEEP_DELAY: Duration = Duration::from_millis(300);

    /// Opens `spec` beside its anchor (or reuses a pane), then equalizes the column heights
    /// and keeps a new column's planned width.
    pub fn open(ctx: &Ctx<'_>, spec: &PaneSpec) -> Result<Opened, Failure> {
        if let Some(key) = &spec.key {
            PaneFiles::clear_done(ctx.dir, key);
        }
        let session = Self::session(ctx, &spec.anchor)?;
        let lock = LayoutLock::acquire(ctx.dir, &session);
        // Measured only for a placement: a reuse does not depend on it.
        let fit = OnceCell::new();
        // A refused split names a block or split that just went away: plan once more on a
        // fresh view.
        let view = ctx.rex.session_view(&session)?;
        let (opened, panes, keep) = match Self::place(ctx, &session, spec, &view, &fit)? {
            Attempt::Done(opened, panes, keep) => (opened, panes, keep),
            Attempt::Stale(_) => {
                let view = ctx.rex.session_view(&session)?;
                match Self::place(ctx, &session, spec, &view, &fit)? {
                    Attempt::Done(opened, panes, keep) => (opened, panes, keep),
                    Attempt::Stale(error) => return Err(error.into()),
                }
            }
        };
        if opened.how == How::Opened {
            Self::equalize_in(
                ctx,
                &session,
                &spec.anchor,
                Some((&opened.block, panes)),
                fit.get().copied(),
            );
        }
        if let Some(keep) = keep {
            Self::keep(ctx, &session, &opened.block, &keep);
            drop(lock);
            (ctx.pause)(Self::KEEP_DELAY);
            let _lock = LayoutLock::acquire(ctx.dir, &session);
            Self::keep(ctx, &session, &opened.block, &keep);
        }
        Ok(opened)
    }

    pub fn open_stack(
        ctx: &Ctx<'_>,
        anchor: &str,
        specs: &[PaneSpec],
    ) -> Result<Vec<Opened>, Failure> {
        let view = ctx.rex.session_view(&Self::session(ctx, anchor)?)?;
        let panes = Self::live(ctx, &view)?;
        let bands: Vec<&Pane> = panes
            .iter()
            .filter(|p| p.kind == PaneKind::Band && p.anchor == anchor)
            .collect();
        let unchanged = bands.len() == specs.len()
            && bands
                .iter()
                .all(|p| specs.iter().any(|s| s.key == p.key && s.rows == p.rows));
        bands.iter().filter(|_| !unchanged).for_each(|p| {
            let _ = ctx.rex.block_close(&p.block);
        });
        specs.iter().map(|spec| Self::open(ctx, spec)).collect()
    }

    /// Shows a sub's `block` beside its caller `anchor`, in the place of the one shown.
    pub fn show(ctx: &Ctx<'_>, block: &str, anchor: &str) -> Result<(), Failure> {
        let session = Self::session(ctx, anchor)?;
        let lock = LayoutLock::acquire(ctx.dir, &session);
        let view = ctx.rex.session_view(&session)?;
        let mut panes = Self::live(ctx, &view)?;
        let fit = Self::fit(ctx, &view, anchor);
        let Some(showing) = Layout::plan_show(&view, &panes, anchor, block, fit)
            .map_err(|e| Failure::new(1, e.to_string()))?
        else {
            return Ok(());
        };
        ctx.rex.block_move(block, &showing.beside, showing.side)?;
        let pane = Pane {
            pane_id: Self::new_id(ctx),
            block: block.to_owned(),
            anchor: anchor.to_owned(),
            col: Some(showing.col),
            kind: PaneKind::Sub,
            label: String::new(),
            key: None,
            rows: None,
            state: PaneState::Running,
            done_at: None,
            host_pid: None,
            runner_pid: None,
            child_pgid: None,
            owner_pid: None,
            created_at: ctx.now(),
        };
        ctx.queue(Op::PaneOpened { pane: pane.clone() })?;
        panes.push(pane);
        let replaced = showing
            .replaces
            .and_then(|id| panes.iter().position(|p| p.pane_id == id))
            .map(|at| panes.remove(at));
        if let Some(old) = &replaced {
            if old.kind == PaneKind::Sub {
                ctx.rex.block_detach(&old.block)?;
            } else {
                ctx.rex.block_close(&old.block)?;
            }
            ctx.queue(Op::PaneClosed {
                pane_id: old.pane_id.clone(),
            })?;
        } else {
            let opened = Some((block, panes));
            Self::equalize_in(ctx, &session, anchor, opened, Some(fit));
        }
        Self::settle(ctx, &session, lock, &showing.keeps, || {
            if replaced.is_none() {
                Self::equalize_in(ctx, &session, anchor, None, Some(fit));
            }
        });
        Ok(())
    }

    /// Takes a sub's `block` off the screen; it keeps running. Nothing when it is not shown.
    pub fn hide(ctx: &Ctx<'_>, block: &str, anchor: &str) -> Result<(), Failure> {
        Self::leave(ctx, block, anchor, |shown| {
            if shown {
                ctx.rex.block_detach(block)?;
            }
            Ok(())
        })
    }

    /// Gives a sub's `block` its own tab. Nothing when it has one.
    pub fn open_tab(ctx: &Ctx<'_>, block: &str, anchor: &str) -> Result<(), Failure> {
        Self::leave(ctx, block, anchor, |shown| {
            let beside = ctx.state()?.panes.iter().any(|p| p.block == block);
            if beside || !shown {
                ctx.rex.block_to_tab(block)?;
            }
            Ok(())
        })
    }

    /// Runs `go`, told whether a window shows `block`, then forgets its place beside `anchor`
    /// and gives the panes left there their sizes back.
    fn leave(
        ctx: &Ctx<'_>,
        block: &str,
        anchor: &str,
        go: impl FnOnce(bool) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let session = Self::session(ctx, block)?;
        let lock = LayoutLock::acquire(ctx.dir, &session);
        let view = ctx.rex.session_view(&session)?;
        go(view.alive(block))?;
        let panes = ctx.state()?.panes;
        let mut rows = panes.iter().filter(|p| p.block == block).peekable();
        if rows.peek().is_none() {
            return Ok(());
        }
        for pane in rows {
            ctx.queue(Op::PaneClosed {
                pane_id: pane.pane_id.clone(),
            })?;
        }
        let fixed = panes
            .iter()
            .find(|p| p.kind == PaneKind::Panel && p.anchor == anchor)
            .map_or(anchor, |p| p.block.as_str());
        let keep = view
            .tree_of(fixed)
            .and_then(|tree| Layout::keep_of(tree, fixed, Dir::Horizontal))
            .map(|keep| (fixed.to_owned(), keep));
        Self::equalize_in(ctx, &session, anchor, None, None);
        Self::settle(ctx, &session, lock, keep.as_slice(), || {
            Self::equalize_in(ctx, &session, anchor, None, None);
        });
        Ok(())
    }

    /// Puts the `keeps` back now and once more after [`Self::KEEP_DELAY`], `again` first.
    fn settle(
        ctx: &Ctx<'_>,
        session: &str,
        lock: LayoutLock,
        keeps: &[(String, LayoutOp)],
        again: impl FnOnce(),
    ) {
        let put_back = || {
            keeps
                .iter()
                .for_each(|(block, keep)| Self::keep(ctx, session, block, keep));
        };
        put_back();
        drop(lock);
        (ctx.pause)(Self::KEEP_DELAY);
        let _lock = LayoutLock::acquire(ctx.dir, session);
        again();
        put_back();
    }

    /// The session holding `block`, asked of Rex every time (P3); `session inspect` resolves a
    /// block of any session.
    fn session(ctx: &Ctx<'_>, block: &str) -> Result<String, Failure> {
        Ok(ctx.rex.session_inspect(block)?.session_id)
    }

    /// Equal heights per column beside `anchor`, against a fresh view. Nothing when the
    /// anchor is gone.
    pub fn equalize(ctx: &Ctx<'_>, anchor: &str) -> Result<(), Failure> {
        let Ok(session) = Self::session(ctx, anchor) else {
            return Ok(());
        };
        let _lock = LayoutLock::acquire(ctx.dir, &session);
        Self::equalize_in(ctx, &session, anchor, None, None);
        Ok(())
    }

    /// Closes the panes that an agent which ended left beside `anchor`: those `is_left` names, but
    /// never one that still has a side agent to bring back.
    pub fn close_left(
        ctx: &Ctx<'_>,
        anchor: &str,
        is_left: impl Fn(&Pane) -> bool,
    ) -> Result<(), Failure> {
        let state = ctx.state()?;
        let is_beside = |p: &&Pane| p.anchor == anchor && state.side_agent_in(&p.block).is_none();
        for pane in state.panes.iter().filter(is_beside).filter(|p| is_left(p)) {
            let _ = ctx.rex.block_close(&pane.block);
            ctx.queue(Op::PaneClosed {
                pane_id: pane.pane_id.clone(),
            })?;
        }
        Ok(())
    }

    /// The planner's view of the tab holding `anchor`: what opening each kind would do, and the
    /// pending resizes (`debug layout plan`).
    pub fn plan(ctx: &Ctx<'_>, anchor: &str) -> Result<Vec<(String, Vec<LayoutOp>)>, Failure> {
        let session = Self::session(ctx, anchor)?;
        let view = ctx.rex.session_view(&session)?;
        let panes = Self::live(ctx, &view)?;
        let fit = Self::fit(ctx, &view, anchor);
        let mut plans = Vec::new();
        for kind in [
            PaneKind::Agent,
            PaneKind::Ask,
            PaneKind::Onboarding,
            PaneKind::Service,
            PaneKind::Init,
            PaneKind::Band,
        ] {
            let req = OpenReq {
                anchor: anchor.to_owned(),
                kind,
                key: None,
            };
            let ops = Layout::plan_open(&view, &panes, &req, ctx.now(), fit)
                .map_err(|e| Failure::new(1, e.to_string()))?;
            plans.push((format!("open {kind:?}").to_lowercase(), ops));
        }
        plans.push((
            "equalize".to_owned(),
            Layout::plan_equalize(&view, &panes, anchor, fit),
        ));
        Ok(plans)
    }

    fn fit(ctx: &Ctx<'_>, view: &RexView, anchor: &str) -> Fit {
        let (tab_columns, tab_rows) = view
            .tree_of(anchor)
            .and_then(|tree| tree.rect(anchor))
            .and_then(|rect| {
                let size = ctx
                    .rex
                    .block_size(anchor)
                    .ok()
                    .filter(|size| *size != Self::UNSHOWN)?;
                Some((
                    (f64::from(size.columns) / rect.w).round() as u16,
                    (f64::from(size.rows) / rect.h).round() as u16,
                ))
            })
            .unzip();
        Fit {
            arrangement: Layout::fit_arrangement(ctx.subagent_layout, tab_columns),
            percent: Layout::fit_agent_column_percent(ctx.subagent_pane_percent, tab_columns),
            narrow_percent: Layout::fit_agent_column_percent(
                Layout::DEFAULT_AGENT_COLUMN_PERCENT,
                tab_columns,
            ),
            strip_percent: Layout::fit_strip_percent(tab_rows),
            tab_rows,
        }
    }

    fn place(
        ctx: &Ctx<'_>,
        session: &str,
        spec: &PaneSpec,
        view: &RexView,
        fit: &OnceCell<Fit>,
    ) -> Result<Attempt, Failure> {
        let mut panes = Self::live(ctx, view)?;
        let req = OpenReq {
            anchor: spec.anchor.clone(),
            kind: spec.kind,
            key: spec.key.clone(),
        };
        let now = ctx.now();
        let ops = match Layout::reusable(view, &panes, &req, now) {
            Some(reuse) => vec![reuse],
            None => {
                let fit = *fit.get_or_init(|| Self::fit(ctx, view, &spec.anchor));
                Layout::plan_open(view, &panes, &req, now, fit)
                    .map_err(|e| Failure::new(1, e.to_string()))?
            }
        };
        let row = |pane_id: &str| {
            panes
                .iter()
                .find(|p| p.pane_id == pane_id)
                .cloned()
                .ok_or_else(|| Failure::new(1, format!("no pane {pane_id}")))
        };
        let mut ops = ops.into_iter();
        let (op, keep) = (ops.next(), ops.next());
        let op = match op {
            Some(op) => op,
            // The band of this key is already there.
            None => {
                let band = panes
                    .iter()
                    .find(|p| {
                        p.anchor == spec.anchor && p.kind == PaneKind::Band && p.key == spec.key
                    })
                    .ok_or_else(|| Failure::new(1, "the planner returned nothing"))?;
                return Ok(Attempt::Done(
                    Opened {
                        pane_id: band.pane_id.clone(),
                        block: band.block.clone(),
                        how: How::Running,
                    },
                    panes,
                    None,
                ));
            }
        };
        match op {
            LayoutOp::Noop { pane } => {
                let pane = row(&pane)?;
                Ok(Attempt::Done(
                    Opened {
                        pane_id: pane.pane_id,
                        block: pane.block,
                        how: How::Running,
                    },
                    panes,
                    None,
                ))
            }
            LayoutOp::Handoff { pane } => {
                let mut pane = row(&pane)?;
                PaneFiles::put(ctx.dir, &pane.pane_id, spec).map_err(Self::io)?;
                let _ = ctx.rex.block_rename(&pane.block, &spec.label);
                pane.kind = spec.kind;
                pane.label = spec.label.clone();
                pane.key = spec.key.clone();
                pane.state = PaneState::Running;
                pane.done_at = None;
                ctx.queue(Op::PaneOpened { pane: pane.clone() })?;
                Ok(Attempt::Done(
                    Opened {
                        pane_id: pane.pane_id,
                        block: pane.block,
                        how: How::Reused,
                    },
                    panes,
                    None,
                ))
            }
            LayoutOp::Resize { .. } | LayoutOp::Keep { .. } => {
                Err(Failure::new(1, "the planner returned a resize"))
            }
            placement @ (LayoutOp::Split { .. } | LayoutOp::NewSplit { .. }) => {
                let pane_id = Self::new_id(ctx);
                PaneFiles::put(ctx.dir, &pane_id, spec).map_err(Self::io)?;
                let terminal = Terminal {
                    label: spec.label.clone(),
                    cwd: spec.cwd.clone(),
                    argv: ctx.pane_argv(&[], &["_pane", &pane_id]),
                    focus: false,
                };
                let created = match placement {
                    LayoutOp::Split {
                        target,
                        side,
                        ratio,
                    } => ctx.rex.split(session, &target, side, ratio, &terminal),
                    LayoutOp::NewSplit {
                        anchor,
                        dir,
                        side,
                        ratio,
                    } => ctx
                        .rex
                        .new_split(session, &anchor, dir, side, ratio, &terminal),
                    _ => return Err(Failure::new(1, "not a placement")),
                };
                let block = match created {
                    Ok(block) => block,
                    Err(error) => {
                        PaneFiles::discard(ctx.dir, &pane_id);
                        return match error {
                            PortError::Failed { .. } => Ok(Attempt::Stale(error)),
                            other => Err(other.into()),
                        };
                    }
                };
                let fit = *fit.get_or_init(|| Self::fit(ctx, view, &spec.anchor));
                let pane = Pane {
                    pane_id: pane_id.clone(),
                    block: block.clone(),
                    anchor: spec.anchor.clone(),
                    col: Layout::column(
                        spec.kind,
                        Layout::arrangement(view, &panes, &spec.anchor, fit.arrangement),
                    ),
                    kind: spec.kind,
                    label: spec.label.clone(),
                    key: spec.key.clone(),
                    rows: spec.rows,
                    state: PaneState::Running,
                    done_at: None,
                    host_pid: None,
                    runner_pid: None,
                    child_pgid: None,
                    owner_pid: None,
                    created_at: ctx.now(),
                };
                ctx.queue(Op::PaneOpened { pane: pane.clone() })?;
                panes.push(pane);
                Ok(Attempt::Done(
                    Opened {
                        pane_id,
                        block,
                        how: How::Opened,
                    },
                    panes,
                    keep,
                ))
            }
        }
    }

    /// Resizes are best effort: equalize is idempotent and the next one catches up. After an
    /// open, `opened` is the new block and the pane rows it was placed among, plus its own.
    fn equalize_in(
        ctx: &Ctx<'_>,
        session: &str,
        anchor: &str,
        opened: Option<(&str, Vec<Pane>)>,
        fit: Option<Fit>,
    ) {
        let mut view = ctx.rex.session_view(session);
        if let (Ok(seen), Some((block, _))) = (&view, &opened)
            && !seen.alive(block)
        {
            view = ctx.rex.session_view(session);
        }
        let Ok(view) = view else {
            return;
        };
        let panes = match opened {
            // A view that still lags the split would prune the new pane: the next equalize
            // catches up.
            Some((block, _)) if !view.alive(block) => return,
            Some((_, panes)) => Self::pruned(ctx, &view, panes),
            None => Self::live(ctx, &view),
        };
        let Ok(panes) = panes else {
            return;
        };
        let fit = fit.unwrap_or_else(|| Self::fit(ctx, &view, anchor));
        for op in Layout::plan_equalize(&view, &panes, anchor, fit) {
            if let LayoutOp::Resize {
                before,
                after,
                dir,
                ratio,
            } = op
            {
                let _ = ctx.rex.resize_pane(session, &before, &after, dir, ratio);
            }
        }
    }

    /// Puts back the width `keep` planned for the new `block`'s split; best effort, as equalize.
    fn keep(ctx: &Ctx<'_>, session: &str, block: &str, keep: &LayoutOp) {
        let Ok(view) = ctx.rex.session_view(session) else {
            return;
        };
        if let Some(LayoutOp::Resize {
            before,
            after,
            dir,
            ratio,
        }) = Layout::plan_keep(&view, block, keep)
        {
            let _ = ctx.rex.resize_pane(session, &before, &after, dir, ratio);
        }
    }

    /// The pane rows, minus those whose block closed in this session (queued as closed).
    fn live(ctx: &Ctx<'_>, view: &RexView) -> Result<Vec<Pane>, Failure> {
        Self::pruned(ctx, view, ctx.state()?.panes)
    }

    fn pruned(ctx: &Ctx<'_>, view: &RexView, mut panes: Vec<Pane>) -> Result<Vec<Pane>, Failure> {
        let gone = Layout::prune(view, &panes);
        for pane_id in &gone {
            ctx.queue(Op::PaneClosed {
                pane_id: pane_id.clone(),
            })?;
        }
        panes.retain(|p| !gone.contains(&p.pane_id));
        Ok(panes)
    }

    fn new_id(ctx: &Ctx<'_>) -> String {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        format!("pane-{:x}-{}-{n}", ctx.now(), std::process::id())
    }

    fn io(error: std::io::Error) -> Failure {
        Failure::new(1, format!("pane spec: {error}"))
    }
}

enum Attempt {
    /// The pane, the rows it was placed among and the width a new column keeps.
    Done(Opened, Vec<Pane>, Option<LayoutOp>),
    Stale(PortError),
}

/// Advisory `flock` serializing one session's layout effects when no core does it (§13.5).
/// It covers Rex calls only, never state, and gives up after 1 s: equalize is idempotent.
pub struct LayoutLock {
    _file: Option<File>,
}

impl LayoutLock {
    const WAIT: Duration = Duration::from_secs(1);
    const RETRY: Duration = Duration::from_millis(20);

    pub fn acquire(dir: &StateDir, session: &str) -> LayoutLock {
        let name: String = session
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let path: PathBuf = dir.path().join("locks").join(format!("layout-{name}.lock"));
        let file = path
            .parent()
            .map(fs::create_dir_all)
            .transpose()
            .ok()
            .and_then(|_| {
                OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(&path)
                    .ok()
            });
        let Some(file) = file else {
            return LayoutLock { _file: None };
        };
        let start = Instant::now();
        loop {
            if file.try_lock().is_ok() {
                return LayoutLock { _file: Some(file) };
            }
            if start.elapsed() >= Self::WAIT {
                return LayoutLock { _file: None };
            }
            thread::sleep(Self::RETRY);
        }
    }
}
