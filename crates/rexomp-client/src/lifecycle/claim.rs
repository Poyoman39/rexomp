//! One agent per conversation: whoever starts one holds the project's claim from the moment it
//! finds no other until its own process, or its pane, is recorded.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::Path;
use std::time::Duration;

use rexomp_domain::ops::Op;
use rexomp_domain::ports::BlockPlace;
use rexomp_domain::state::{AgentProcess, RexompTab, RexompTabStatus, State};
use rexomp_exec::Process;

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
    const RETRY: Duration = Duration::from_millis(20);
    /// As long for a holder, which only makes a few Rex calls: a suspended one never lets go.
    const RETRIES: usize = 500;

    pub fn take(ctx: &Ctx<'_>) -> Result<Claim, Failure> {
        let path = ctx.dir.path().join("locks").join("agents.lock");
        let failed = |error| Failure::new(1, format!("{}: {error}", path.display()));
        let lock = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| {
                OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(&path)
            })
            .map_err(failed)?;
        for _ in 0..Self::RETRIES {
            match lock.try_lock() {
                Ok(()) => return Ok(Claim { lock }),
                Err(TryLockError::WouldBlock) => (ctx.pause)(Self::RETRY),
                Err(TryLockError::Error(error)) => return Err(failed(error)),
            }
        }
        Err(Failure::new(
            1,
            format!(
                "another rexomp command is starting an agent and does not finish: end it, then try again (it holds {})",
                path.display()
            ),
        ))
    }

    /// The claim and the state under it, once none of the `agents` it names runs any more.
    pub fn once_ended(
        ctx: &Ctx<'_>,
        agents: impl Fn(&State) -> Vec<AgentProcess>,
    ) -> Result<(Claim, State), Failure> {
        let mut tries = 0;
        loop {
            let claim = Self::take(ctx)?;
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
        Process::runs(agent.pid, agent.started)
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
        Self::check_worktree(&tab)?;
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
            process: Self::process(pid),
        })
    }

    /// The running process `pid`, as it is recorded.
    pub fn process(pid: u32) -> AgentProcess {
        AgentProcess {
            pid,
            started: Process::started(pid),
        }
    }

    /// Refuses a tab whose agent has no folder left to work in.
    pub fn check_worktree(tab: &RexompTab) -> Result<(), Failure> {
        if tab.in_place || Path::new(&tab.worktree).is_dir() {
            return Ok(());
        }
        Err(Failure::new(
            1,
            format!(
                "its worktree {} is gone; finish it from the main checkout with `rexomp wrap --slug {} --result cancelled`",
                tab.worktree, tab.slug
            ),
        ))
    }
}
