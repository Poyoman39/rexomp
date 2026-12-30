//! `respawn <slug>…` (§9, E-W7): reopen a rexompTab's tab in its worktree, resuming its session.

use std::path::Path;

use rexomp_agent::AgentKind;
use rexomp_domain::naming::Naming;
use rexomp_domain::ops::Op;
use rexomp_domain::state::RexompTabStatus;

use super::claim::Claim;
use super::spawn::SpawnCommand;
use super::{Console, Ctx, Failure};
use crate::agent::ModelFlags;
use crate::layout::LayoutExec;

pub struct RespawnCommand;

impl RespawnCommand {
    /// Each slug on its own: a refusal is reported and the others still run. `Ok(false)` when any
    /// slug failed. `flags` replace what the record says, from now on.
    pub fn run(
        ctx: &Ctx<'_>,
        slugs: &[String],
        flags: ModelFlags<'_>,
        console: &mut dyn Console,
    ) -> Result<bool, Failure> {
        let mut all = true;
        for slug in slugs {
            if let Err(error) = Self::one(ctx, slug, flags, console) {
                console.warn(&format!("rexomp: respawn {slug}: {error}"));
                all = false;
            }
        }
        Ok(all)
    }

    fn one(
        ctx: &Ctx<'_>,
        slug: &str,
        flags: ModelFlags<'_>,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        if !Naming::slug_valid(slug) {
            return Err(Failure::new(1, "invalid slug"));
        }
        let shown = ctx.rexomp_tab(&ctx.state()?, slug)?;
        if shown.status != RexompTabStatus::Active {
            return Err(Failure::new(1, "not active"));
        }
        let kind = AgentKind::recorded(shown.agent.as_deref()).map_err(|error| {
            Failure::new(
                1,
                format!(
                    "{error}, so this tab cannot be reopened; finish it with `rexomp wrap --slug {slug}`, or spawn a new one"
                ),
            )
        })?;
        flags.check(kind, None)?;
        // Once its agent ended, an open pane is the shell that a restart of Rex left in its place.
        if let Some(block) = shown.block.as_deref()
            && shown.agent_process.as_ref().is_none_or(Claim::runs)
            && ctx.rex.block_inspect(block).is_ok()
        {
            return Err(Failure::new(1, format!("its pane {block} is still open")));
        }
        let (claim, state) = Claim::once_ended(ctx, |state| Claim::agent_of(state, slug))?;
        let mut rexomp_tab = ctx.rexomp_tab(&state, slug)?;
        if rexomp_tab.block != shown.block || rexomp_tab.status != shown.status {
            return Err(Failure::new(1, "it changed meanwhile: try again"));
        }
        if !rexomp_tab.in_place && !Path::new(&rexomp_tab.worktree).is_dir() {
            return Err(Failure::new(
                1,
                format!(
                    "its worktree {} is gone; finish it from the main checkout with `rexomp wrap --slug {slug} --result cancelled`",
                    rexomp_tab.worktree
                ),
            ));
        }
        let session = match ctx.env.rex_block.as_deref() {
            Some(block) => ctx.session_of(block)?,
            None => rexomp_tab
                .rex_session
                .clone()
                .ok_or_else(|| Failure::new(1, "no Rex session: run respawn inside a Rex pane"))?,
        };
        if let Some(model) = flags.model {
            rexomp_tab.model = Some(model.to_owned());
        }
        if let Some(effort) = flags.effort {
            rexomp_tab.effort = Some(effort.to_owned());
        }
        SpawnCommand::open_tab(ctx, &claim, &rexomp_tab, &session, true)?;
        drop(claim);
        let old = rexomp_tab.block.as_deref().unwrap_or_default();
        if ctx.rex.block_inspect(old).is_ok() {
            LayoutExec::close_left(ctx, old, |_| true)?;
            let _ = ctx.rex.block_close(old);
        }
        for pane in state.panes.iter().filter(|pane| pane.anchor == old) {
            ctx.queue(Op::PaneClosed {
                pane_id: pane.pane_id.clone(),
            })?;
        }
        let place = if rexomp_tab.in_place {
            "the main checkout"
        } else {
            rexomp_tab.worktree.as_str()
        };
        console.out(&format!("respawned {slug} in {place}"));
        Ok(())
    }
}
