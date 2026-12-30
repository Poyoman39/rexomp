//! `rexomp`, `rexomp master` and `rexomp resume` (§5.4, §10.1): make this pane a master. Everything here is
//! local or a short Rex call; running the agent is the caller's job.

use std::path::Path;

use rexomp_domain::ops::Op;
use rexomp_domain::state::{AgentDefaults, AgentProcess, Master, State};
use rexomp_exec::Process;

use super::claim::Claim;
use super::{Ctx, Failure};
use crate::agent::StartSettings;

pub struct MasterCommand;

impl MasterCommand {
    /// Hands over the recorded [`AgentDefaults`], as JSON, to a master started anew.
    pub const DEFAULTS: &str = "--defaults";

    /// The master session to resume in `block`: the one that pane had, else the most recently
    /// active, whose file still exists and that no live process holds, whichever pane it is in.
    pub fn resume_from<'a>(state: &'a State, block: &str) -> Option<&'a Master> {
        let mut masters: Vec<&Master> = state.masters.iter().collect();
        masters.sort_by_key(|m| (m.block != block, std::cmp::Reverse(m.last_active_at)));
        let held: Vec<&Option<String>> = masters
            .iter()
            .filter(|m| Self::process(m).as_ref().is_some_and(Claim::runs))
            .map(|m| &m.session_file)
            .collect();
        masters
            .into_iter()
            .find(|m| !held.contains(&&m.session_file) && Self::session(m).is_some())
    }

    /// The master Rex brings back in `block`, whether it had a session yet or not.
    pub fn restored<'a>(state: &'a State, block: &str) -> Option<&'a Master> {
        state.masters.iter().find(|m| m.block == block)
    }

    /// The agent of the master recorded in `block`.
    pub fn agent_in(state: &State, block: &str) -> Option<AgentProcess> {
        Self::restored(state, block).and_then(Self::process)
    }

    /// The masters recorded in `block` or on its conversation, which may have moved to another pane.
    pub fn agents_of(state: &State, block: &str) -> Vec<AgentProcess> {
        let file = Self::restored(state, block).and_then(|m| m.session_file.as_ref());
        state
            .masters
            .iter()
            .filter(|m| m.block == block || file.is_some() && m.session_file.as_ref() == file)
            .filter_map(Self::process)
            .collect()
    }

    /// Its session file, while it exists.
    pub fn session(master: &Master) -> Option<&str> {
        master
            .session_file
            .as_deref()
            .filter(|file| Path::new(file).is_file())
    }

    fn process(master: &Master) -> Option<AgentProcess> {
        master.pid.map(|pid| AgentProcess {
            pid,
            started: master.pid_started,
        })
    }

    /// Records the agent's own process, until the agent does: it could outlive this one.
    pub fn record_agent(ctx: &Ctx<'_>, master: &Master, pid: u32) -> Result<(), Failure> {
        ctx.queue(Op::MasterStarted {
            master: Master {
                pid: Some(pid),
                pid_started: Process::started(pid),
                ..master.clone()
            },
        })
    }

    /// Records this pane as a master. The pid is this process's until the agent reports its own.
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
        let pid = std::process::id();
        let master = Master {
            id: block.to_owned(),
            block: block.to_owned(),
            rex_session,
            window,
            pid: Some(pid),
            pid_started: Process::started(pid),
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
