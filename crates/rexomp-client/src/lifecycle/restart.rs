use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rexomp_agent::AgentKind;
use rexomp_domain::ops::Op;
use rexomp_domain::ports::Terminal;
use rexomp_domain::state::{Master, RexompTab, RexompTabStatus};
use rexomp_exec::Process;
use rexomp_exec::atomic::Atomic;
use rexomp_store::paths::StateDir;
use serde_json::{Value, json};

use super::init::InitFiles;
use super::master::MasterCommand;
use super::respawn::RespawnCommand;
use super::{Console, Ctx, Failure};
use crate::agent::{AgentChoice, ModelFlags};
use crate::rpc::Core;

pub struct RestartCommand;

pub struct Targets {
    masters: Vec<Master>,
    tabs: Vec<RexompTab>,
    /// Their running subs, which closing them would stop.
    subs: usize,
}

pub struct Closed {
    masters: Vec<(Master, bool)>,
    tabs: Vec<RexompTab>,
}

impl RestartCommand {
    const POLL: Duration = Duration::from_secs(2);
    const STEP: Duration = Duration::from_millis(100);
    const TRIES: usize = 100;

    fn get_waiting_file(dir: &StateDir) -> PathBuf {
        dir.path().join("restart.json")
    }

    fn get_now_file(dir: &StateDir) -> PathBuf {
        dir.path().join("restart-now")
    }

    pub fn get_waiting(dir: &StateDir) -> Option<u64> {
        let text = std::fs::read_to_string(Self::get_waiting_file(dir)).ok()?;
        let waiting: Value = serde_json::from_str(&text).ok()?;
        waiting["pid"]
            .as_u64()
            .and_then(|pid| u32::try_from(pid).ok())
            .filter(|pid| Process::alive(*pid))?;
        waiting["waiting"].as_u64()
    }

    pub fn request_now(dir: &StateDir) -> std::io::Result<()> {
        std::fs::write(Self::get_now_file(dir), b"")
    }

    pub fn get_targets(ctx: &Ctx<'_>) -> Result<Targets, Failure> {
        let state = ctx.state()?;
        let mut masters: Vec<Master> = state
            .masters
            .iter()
            .filter(|master| Self::reopens(master.agent.as_deref()))
            .filter(|master| master.pid.is_some_and(Process::alive))
            .filter_map(|master| {
                let place = ctx.rex.block_inspect(&master.block).ok()?;
                Some(Master {
                    rex_session: place.session_id,
                    window: place.block.window_id,
                    ..master.clone()
                })
            })
            .collect();
        masters.sort_by_key(|master| Reverse(master.last_active_at));
        let tabs: Vec<RexompTab> = state
            .rexomp_tabs
            .iter()
            .filter(|tab| tab.status == RexompTabStatus::Active)
            .filter(|tab| Self::reopens(tab.agent.as_deref()))
            .filter(|tab| {
                let init = InitFiles::new(ctx, &tab.slug);
                !(init.log().exists() && init.exit().is_none())
            })
            .filter_map(|tab| {
                let place = ctx.rex.block_inspect(tab.block.as_deref()?).ok()?;
                Some(RexompTab {
                    rex_session: Some(place.session_id),
                    window: Some(place.block.window_id),
                    ..tab.clone()
                })
            })
            .collect();
        let subs = Self::blocks(&masters, &tabs)
            .map(|block| state.running_subs(block).count())
            .sum();
        Ok(Targets {
            masters,
            tabs,
            subs,
        })
    }

    fn blocks<'a>(masters: &'a [Master], tabs: &'a [RexompTab]) -> impl Iterator<Item = &'a str> {
        masters
            .iter()
            .map(|master| master.block.as_str())
            .chain(tabs.iter().filter_map(|tab| tab.block.as_deref()))
    }

    /// An agent rexomp no longer runs is left open: closed, it could not come back.
    fn reopens(agent: Option<&str>) -> bool {
        AgentKind::recorded(agent).is_ok()
    }

    /// An agent waiting for its sub looks idle: the sub counts instead.
    pub(super) fn count_busy(ctx: &Ctx<'_>, targets: &Targets) -> u64 {
        let agents = Core::agent_status(ctx.dir).unwrap_or_default();
        let working = Self::blocks(&targets.masters, &targets.tabs)
            .filter(|block| agents.get_state(block) == "working")
            .count();
        u64::try_from(working + targets.subs).unwrap_or(u64::MAX)
    }

    pub fn wait(ctx: &Ctx<'_>, console: &mut dyn Console) -> Result<(), Failure> {
        let waiting_file = Self::get_waiting_file(ctx.dir);
        let now_file = Self::get_now_file(ctx.dir);
        let _ = std::fs::remove_file(&now_file);
        let found = std::iter::repeat_with(|| {
            Self::get_targets(ctx).map(|targets| Self::count_busy(ctx, &targets))
        })
        .find(|busy| match busy {
            Ok(count) if *count > 0 && !now_file.exists() => {
                let waiting = json!({"waiting": count, "pid": std::process::id()});
                let _ = Atomic::write(
                    &ctx.dir.tmp(),
                    &waiting_file,
                    waiting.to_string().as_bytes(),
                );
                (ctx.pause)(Self::POLL);
                false
            }
            _ => true,
        });
        let _ = std::fs::remove_file(&waiting_file);
        let _ = std::fs::remove_file(&now_file);
        match found {
            Some(Ok(count)) if count > 0 => {
                console.out(&format!("{count} agents still working: restarting anyway"));
                Ok(())
            }
            Some(Err(error)) => Err(error),
            _ => Ok(()),
        }
    }

    pub fn close(ctx: &Ctx<'_>, targets: Targets) -> Closed {
        targets
            .tabs
            .iter()
            .filter_map(|tab| tab.block.as_deref())
            .for_each(|block| {
                let _ = ctx.rex.block_close(block);
            });
        let masters = targets
            .masters
            .into_iter()
            .map(|master| {
                let focus = ctx
                    .rex
                    .session_inspect(&master.rex_session)
                    .is_ok_and(|session| session.active_window_id.as_ref() == Some(&master.window));
                let _ = ctx.rex.block_close(&master.block);
                (0..Self::TRIES).any(|_| {
                    (ctx.pause)(Self::STEP);
                    !master.pid.is_some_and(Process::alive)
                });
                (master, focus)
            })
            .collect();
        Closed {
            masters,
            tabs: targets.tabs,
        }
    }

    pub fn reopen(ctx: &Ctx<'_>, closed: &Closed, console: &mut dyn Console) {
        closed.masters.iter().for_each(|(master, focus)| {
            if let Err(error) = Self::reopen_master(ctx, master, *focus, console) {
                console.warn(&format!(
                    "rexomp: restart: master {}: {}",
                    master.id, error.message
                ));
            }
        });
        closed
            .tabs
            .iter()
            .for_each(|tab| Self::respawn_tab(ctx, tab, console));
    }

    /// `resume` takes the agent and its settings back from the state; a master closed before it had
    /// a session is started anew with its own.
    fn reopen_args(master: &Master) -> Vec<String> {
        let resumable = master
            .session_file
            .as_deref()
            .is_some_and(|file| Path::new(file).is_file());
        if resumable {
            return vec!["resume".to_owned()];
        }
        let agent = master
            .agent
            .as_deref()
            .map(|agent| [AgentChoice::FLAG, agent]);
        let named = ModelFlags {
            model: master.model.as_deref(),
            effort: master.effort.as_deref(),
        };
        let defaults = master
            .defaults
            .as_ref()
            .and_then(|defaults| serde_json::to_string(defaults).ok())
            .map(|defaults| [MasterCommand::DEFAULTS.to_owned(), defaults]);
        std::iter::once("master")
            .chain(agent.into_iter().flatten())
            .chain(named.args())
            .map(str::to_owned)
            .chain(defaults.into_iter().flatten())
            .collect()
    }

    fn reopen_master(
        ctx: &Ctx<'_>,
        master: &Master,
        focus: bool,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        let args = Self::reopen_args(master);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let terminal = Terminal {
            label: format!("Master: {}", ctx.project),
            cwd: ctx.root.clone(),
            argv: ctx.pane_argv(&[], &args),
            focus,
        };
        let created = ctx.rex.window_new(&master.rex_session, &terminal)?;
        let (Some(window), Some(block)) = (created.window_id, created.block_ids.into_iter().next())
        else {
            return Err(Failure::new(
                1,
                "rex window new returned no window or block",
            ));
        };
        let _ = ctx
            .rex
            .window_move_after(&master.rex_session, &window, &master.window);
        let registered = (0..Self::TRIES).any(|_| {
            (ctx.pause)(Self::STEP);
            ctx.state()
                .is_ok_and(|state| state.masters.iter().any(|m| m.block == block))
        });
        if registered {
            ctx.queue(Op::MasterEnded {
                id: master.id.clone(),
            })?;
            console.out(&format!("restarted the master in {window}"));
        } else {
            console.warn(&format!(
                "rexomp: restart: the master in {window} did not start"
            ));
        }
        let _ = ctx.rex.window_close(&master.rex_session, &master.window);
        Ok(())
    }

    fn respawn_tab(ctx: &Ctx<'_>, tab: &RexompTab, console: &mut dyn Console) {
        let slug = std::slice::from_ref(&tab.slug);
        if !RespawnCommand::run(ctx, slug, ModelFlags::default(), console).unwrap_or(false) {
            return;
        }
        let (Some(session), Some(old)) = (tab.rex_session.as_deref(), tab.window.as_deref()) else {
            return;
        };
        let new = ctx.state().ok().and_then(|state| {
            state
                .rexomp_tabs
                .into_iter()
                .find(|respawned| respawned.slug == tab.slug)
                .and_then(|respawned| respawned.window)
        });
        if let Some(new) = new {
            let _ = ctx.rex.window_move_after(session, &new, old);
        }
        let _ = ctx.rex.window_close(session, old);
    }
}
