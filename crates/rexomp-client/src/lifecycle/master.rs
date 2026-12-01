//! `rexomp` and `rexomp master` (§5.4, §10.1): take the user to a live master, or make this pane
//! one. Everything here is local or a short Rex call; exec'ing omp is the caller's job.

use std::path::Path;

use rexomp_domain::ops::Op;
use rexomp_domain::ports::PortError;
use rexomp_domain::state::{Master, State};
use rexomp_exec::Process;

use super::{Console, Ctx, Failure};

pub enum Focused {
    /// The app now shows that master.
    Selected(Master),
    /// No Rex app is connected: where it runs was printed.
    Reported(Master),
}

pub struct MasterCommand;

impl MasterCommand {
    /// Live masters other than the one in `block`, most recently active first (§5.4).
    pub fn live(state: &State, block: Option<&str>) -> Vec<Master> {
        let mut live: Vec<Master> = state
            .masters
            .iter()
            .filter(|m| Some(m.block.as_str()) != block && m.pid.is_some_and(Process::alive))
            .cloned()
            .collect();
        live.sort_by_key(|m| std::cmp::Reverse(m.last_active_at));
        live
    }

    /// Selects `master` in the first connected Rex app.
    pub fn focus(
        ctx: &Ctx<'_>,
        master: Master,
        console: &mut dyn Console,
    ) -> Result<Focused, Failure> {
        let apps = ctx.rex.apps()?;
        let Some(app) = apps.first() else {
            console.out(&format!(
                "rexomp: the master of {} runs in Rex session {}, tab {}; no Rex app is connected",
                ctx.project, master.rex_session, master.window
            ));
            return Ok(Focused::Reported(master));
        };
        match ctx
            .rex
            .select(&app.client_id, &master.rex_session, &master.window)
        {
            Ok(()) => Ok(Focused::Selected(master)),
            Err(error @ PortError::RemoteControlOff) => {
                console.out(&format!(
                    "rexomp: {error}; the master of {} runs in Rex session {}, tab {}",
                    ctx.project, master.rex_session, master.window
                ));
                Ok(Focused::Reported(master))
            }
            Err(error) => Err(error.into()),
        }
    }

    /// The omp session to resume in `block`: the most recently active master's file that still
    /// exists and that no live process holds (omp moves a second writer to a sibling file anyway).
    pub fn resume_file(state: &State, block: &str) -> Option<String> {
        let mut masters: Vec<&Master> = state.masters.iter().collect();
        masters.sort_by_key(|m| std::cmp::Reverse(m.last_active_at));
        masters
            .into_iter()
            .filter(|m| m.block == block || !m.pid.is_some_and(Process::alive))
            .filter_map(|m| m.omp_session_file.clone())
            .find(|file| Path::new(file).is_file())
    }

    /// Records this pane as a master. The pid is this process's, which becomes omp by exec.
    pub fn register(ctx: &Ctx<'_>, block: &str, resume: Option<String>) -> Result<Master, Failure> {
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
            omp_session_file: resume,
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
