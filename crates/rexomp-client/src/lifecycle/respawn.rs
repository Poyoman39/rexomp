//! `respawn <slug>…` (§9, E-W7): reopen a worker's tab in its worktree, resuming its omp session.

use std::path::Path;

use rexomp_domain::naming::Naming;
use rexomp_domain::ops::Op;
use rexomp_domain::state::WorkerStatus;

use super::spawn::SpawnCommand;
use super::{Console, Ctx, Failure};

pub struct RespawnCommand;

impl RespawnCommand {
    /// Each slug on its own: a refusal is reported and the others still run. `Ok(false)` when any
    /// slug failed.
    pub fn run(
        ctx: &Ctx<'_>,
        slugs: &[String],
        model: Option<&str>,
        console: &mut dyn Console,
    ) -> Result<bool, Failure> {
        let mut all = true;
        for slug in slugs {
            if let Err(error) = Self::one(ctx, slug, model, console) {
                console.warn(&format!("rexomp: respawn {slug}: {error}"));
                all = false;
            }
        }
        Ok(all)
    }

    fn one(
        ctx: &Ctx<'_>,
        slug: &str,
        model: Option<&str>,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        if !Naming::slug_valid(slug) {
            return Err(Failure::new(1, "invalid slug"));
        }
        let state = ctx.state()?;
        let mut worker = ctx.worker(&state, slug)?;
        if worker.status != WorkerStatus::Active {
            return Err(Failure::new(1, "not active"));
        }
        if let Some(block) = worker.block.as_deref()
            && ctx.rex.block_inspect(block).is_ok()
        {
            return Err(Failure::new(1, format!("its pane {block} is still open")));
        }
        if !Path::new(&worker.worktree).is_dir() {
            return Err(Failure::new(
                1,
                format!(
                    "its worktree {} is gone; finish it from the main checkout with `rexomp-next wrap --slug {slug} --result cancelled`",
                    worker.worktree
                ),
            ));
        }
        let session = match ctx.env.rex_block.as_deref() {
            Some(block) => ctx.session_of(block)?,
            None => worker
                .rex_session
                .clone()
                .ok_or_else(|| Failure::new(1, "no Rex session: run respawn inside a Rex pane"))?,
        };
        if let Some(model) = model {
            worker.model = Some(model.to_owned());
        }
        let old = worker.block.clone();
        SpawnCommand::open_tab(ctx, &worker, &session, true)?;
        for pane in state
            .panes
            .iter()
            .filter(|pane| Some(&pane.anchor) == old.as_ref())
        {
            ctx.queue(Op::PaneClosed {
                pane_id: pane.pane_id.clone(),
            })?;
        }
        console.out(&format!("respawned {slug} in {}", worker.worktree));
        Ok(())
    }
}
