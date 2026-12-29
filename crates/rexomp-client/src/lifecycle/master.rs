//! `rexomp`, `rexomp master` and `rexomp resume` (§5.4, §10.1): make this pane a master. Everything here is
//! local or a short Rex call; exec'ing omp is the caller's job.

use std::path::Path;

use rexomp_domain::ops::Op;
use rexomp_domain::state::{AgentDefaults, Master, State};
use rexomp_exec::Process;

use super::{Ctx, Failure};
use crate::agent::StartSettings;

pub struct MasterCommand;

impl MasterCommand {
    /// Hands over the recorded [`AgentDefaults`], as JSON, to a master started anew.
    pub const DEFAULTS: &str = "--defaults";

    /// The master session to resume in `block`: the most recently active master whose file still
    /// exists and that no live process holds (omp moves a second writer to a sibling file anyway).
    pub fn resume_from<'a>(state: &'a State, block: &str) -> Option<&'a Master> {
        let mut masters: Vec<&Master> = state.masters.iter().collect();
        masters.sort_by_key(|m| std::cmp::Reverse(m.last_active_at));
        masters
            .into_iter()
            .filter(|m| m.block == block || !m.pid.is_some_and(Process::alive))
            .find(|m| {
                m.session_file
                    .as_deref()
                    .is_some_and(|file| Path::new(file).is_file())
            })
    }

    /// Records this pane as a master. The pid is this process's, which becomes omp by exec.
    pub fn register(
        ctx: &Ctx<'_>,
        block: &str,
        resume: Option<String>,
        start: &StartSettings,
        defaults: Option<AgentDefaults>,
    ) -> Result<Master, Failure> {
        let (rex_session, window) = ctx
            .rex
            .block_inspect(block)
            .map(|place| (place.session_id, place.block.window_id))?;
        let now = ctx.now();
        let master = Master {
            id: block.to_owned(),
            block: block.to_owned(),
            rex_session,
            window,
            pid: Some(std::process::id()),
            session_file: resume,
            agent: Some(start.kind.name().to_owned()),
            model: start.named.model.clone(),
            effort: start.named.effort.clone(),
            defaults,
            started_at: now,
            last_active_at: now,
            dashboard_block: None,
        };
        ctx.queue(Op::MasterStarted {
            master: master.clone(),
        })?;
        Ok(master)
    }
}
