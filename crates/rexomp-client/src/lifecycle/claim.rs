//! One agent per conversation: whoever starts one holds the project's claim from the moment it
//! finds no other until its own process, or its pane, is recorded.

use std::fs::{self, File, OpenOptions};
use std::time::Duration;

use rexomp_domain::ops::Op;
use rexomp_domain::ports::BlockPlace;
use rexomp_domain::state::{AgentProcess, RexompTab, RexompTabStatus, State};
use rexomp_exec::Process;
use rexomp_store::paths::StateDir;

use super::{Ctx, Failure};

/// Released when dropped, or by the kernel with its process.
pub struct Claim {
    lock: File,
}

impl Drop for Claim {
    /// Explicitly: a child that another thread forks meanwhile holds a copy of the descriptor.
    fn drop(&mut self) {
        let _ = self.lock.unlock();
    }
}

impl Claim {
    const STEP: Duration = Duration::from_millis(100);
    /// An agent whose pane just closed gets 10 s to end.
    const TRIES: usize = 100;

    pub fn take(dir: &StateDir) -> Result<Claim, Failure> {
        let path = dir.path().join("locks").join("agents.lock");
        path.parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| {
                OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(&path)
            })
            .and_then(|lock| lock.lock().map(|()| Claim { lock }))
            .map_err(|error| Failure::new(1, format!("{}: {error}", path.display())))
    }

    /// The claim and the state under it, once none of the `agents` it names runs any more.
    pub fn once_ended(
        ctx: &Ctx<'_>,
        agents: impl Fn(&State) -> Vec<AgentProcess>,
    ) -> Result<(Claim, State), Failure> {
        let mut tries = 0;
        loop {
            let claim = Self::take(ctx.dir)?;
            let state = ctx.state()?;
            let Some(agent) = agents(&state).into_iter().find(Self::runs) else {
                return Ok((claim, state));
            };
            if tries == Self::TRIES {
                return Err(Failure::new(
                    1,
                    format!(
                        "another agent has its conversation open (pid {})",
                        agent.pid
                    ),
                ));
            }
            tries += 1;
            drop(claim);
            (ctx.pause)(Self::STEP);
        }
    }

    pub fn runs(agent: &AgentProcess) -> bool {
        Process::is_same(agent.pid, agent.seen_at)
    }

    pub fn agent_of(state: &State, slug: &str) -> Vec<AgentProcess> {
        state
            .rexomp_tabs
            .iter()
            .filter(|tab| tab.slug == slug)
            .filter_map(|tab| tab.agent_process)
            .collect()
    }

    /// Makes this process the one that runs the agent of `slug`. `restored`: its pane, when Rex
    /// brought it back; the tab may have ended, or moved to another pane, since.
    pub fn tab(
        ctx: &Ctx<'_>,
        slug: &str,
        restored: Option<&BlockPlace>,
    ) -> Result<RexompTab, Failure> {
        let (_claim, state) = Self::once_ended(ctx, |state| Self::agent_of(state, slug))?;
        let tab = ctx.rexomp_tab(&state, slug)?;
        if let Some(place) = restored {
            if tab.status != RexompTabStatus::Active
                || tab.block.as_ref() != Some(&place.block.block_id)
            {
                return Err(Failure::new(
                    1,
                    format!("{slug} no longer runs in this pane"),
                ));
            }
            // Rex may have announced the pane as closed when it stopped.
            ctx.queue(Op::RexompTabRexTab {
                slug: slug.to_owned(),
                rex_session: place.session_id.clone(),
                block: place.block.block_id.clone(),
                window: place.block.window_id.clone(),
                tab: "open".to_owned(),
                model: None,
                effort: None,
            })?;
        }
        Self::record(ctx, slug, std::process::id())?;
        Ok(tab)
    }

    pub fn record(ctx: &Ctx<'_>, slug: &str, pid: u32) -> Result<(), Failure> {
        ctx.queue(Op::RexompTabAgent {
            slug: slug.to_owned(),
            process: AgentProcess {
                pid,
                seen_at: ctx.now(),
            },
        })
    }
}
