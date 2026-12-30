//! `respawn <slug>…` (§9, E-W7): reopen a rexompTab's tab in its worktree, resuming its session.

use rexomp_agent::AgentKind;
use rexomp_domain::naming::Naming;
use rexomp_domain::ops::Op;
use rexomp_domain::state::{RexompTab, RexompTabStatus, State};

use super::claim::Claim;
use super::master::MasterCommand;
use super::spawn::SpawnCommand;
use super::{Console, Ctx, Failure};
use crate::agent::ModelFlags;

/// The pane a tab had.
struct OldPane<'a> {
    block: &'a str,
    /// Rex still has it, as a shell.
    is_left: bool,
}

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
        let mut left = Vec::new();
        for slug in slugs {
            if let Err(error) = Self::one(ctx, slug, flags, &mut left, console) {
                console.warn(&format!("rexomp: respawn {slug}: {error}"));
                all = false;
            }
        }
        // It may run in one of them, and ends with it.
        left.sort_by_key(|block| Some(block) == ctx.env.rex_block.as_ref());
        for block in &left {
            let _ = ctx.rex.block_close(block);
        }
        Ok(all)
    }

    /// `None` when there is none to care for: it never had one, or a master started there since.
    /// Refuses when its agent, or anything else but a shell at its prompt, runs there.
    fn old_pane<'a>(
        ctx: &Ctx<'_>,
        state: &State,
        tab: &'a RexompTab,
    ) -> Result<Option<OldPane<'a>>, Failure> {
        let Some(block) = tab.block.as_deref() else {
            return Ok(None);
        };
        let agent_runs = tab.agent_process.as_ref().is_some_and(Claim::runs);
        if !agent_runs && MasterCommand::agent_in(state, block).is_some_and(|m| Claim::runs(&m)) {
            return Ok(None);
        }
        let is_left = ctx.rex.block_inspect(block).is_ok();
        // Typed in that very shell, this command is what runs there; an agent's has a role.
        let is_own = ctx.env.role.is_none() && ctx.env.rex_block.as_deref() == Some(block);
        if is_left && (agent_runs || !is_own && !ctx.is_left_shell(block)) {
            return Err(Failure::new(1, format!("its pane {block} is still open")));
        }
        Ok(Some(OldPane { block, is_left }))
    }

    fn one(
        ctx: &Ctx<'_>,
        slug: &str,
        flags: ModelFlags<'_>,
        left: &mut Vec<String>,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        if !Naming::slug_valid(slug) {
            return Err(Failure::new(1, "invalid slug"));
        }
        let before = ctx.state()?;
        let shown = ctx.rexomp_tab(&before, slug)?;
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
        let old = Self::old_pane(ctx, &before, &shown)?;
        let (claim, state) = Claim::once_ended(ctx, |state| Claim::agent_of(state, slug))?;
        let mut rexomp_tab = ctx.rexomp_tab(&state, slug)?;
        if rexomp_tab.block != shown.block || rexomp_tab.status != shown.status {
            return Err(Failure::new(1, "it changed meanwhile: try again"));
        }
        Claim::check_worktree(&rexomp_tab)?;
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
        if let Some(OldPane { block, is_left }) = old {
            let beside = state.panes.iter().filter(|pane| pane.anchor == block);
            for pane in beside {
                left.extend(is_left.then(|| pane.block.clone()));
                ctx.queue(Op::PaneClosed {
                    pane_id: pane.pane_id.clone(),
                })?;
            }
            left.extend(is_left.then(|| block.to_owned()));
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
