//! `_run-agent`: the ask, setup, dashboard and trigger agents. All but the ask ones are recorded
//! while they run, and come back after a restart of the Rex server (§9.1).

use std::path::Path;
use std::process::ExitCode;

use rexomp_agent::prompt::Role;
use rexomp_agent::{AgentKind, ModelArgs, Start};
use rexomp_client::agent::{ModelFlags, StartSettings};
use rexomp_client::layout::LayoutExec;
use rexomp_client::lifecycle::agent_pane::AgentPane;
use rexomp_client::lifecycle::claim::Claim;
use rexomp_client::lifecycle::{Ctx, Failure};
use rexomp_client::pane::Host;
use rexomp_core::session::Session;
use rexomp_domain::ops::Op;
use rexomp_domain::state::{Pane, SideAgent};
use rexomp_rex::RexCli;

use super::master::Launch;

/// What `_run-agent` is asked to start.
pub(super) struct Request<'a> {
    pub(super) role: &'a str,
    /// The agent's first message.
    pub(super) file: &'a Path,
    pub(super) model: Option<&'a str>,
    pub(super) agent: Option<&'a str>,
    /// Its folder; the main checkout without one.
    pub(super) cwd: Option<&'a Path>,
    pub(super) trigger: Option<&'a str>,
    pub(super) is_transient: bool,
}

pub(super) struct SideAgentCli;

impl SideAgentCli {
    const CLOSE_ON_APPLY: &str = "REXOMP_CLOSE_ON_APPLY";
    const MASTER_BLOCK: &str = "REXOMP_MASTER_BLOCK";

    /// Runs the agent with its role and its guard, until it ends.
    pub(super) fn run(
        session: &Session,
        ctx: &Ctx<'_>,
        request: &Request<'_>,
    ) -> Result<ExitCode, Failure> {
        let role = Self::role(request.role)?;
        let text = Self::text(role, request.file)?;
        let flags = ModelFlags {
            model: request.model,
            effort: None,
        };
        let settings = StartSettings::choose(&session.config, role.name(), request.agent, flags)?;
        let started = settings.resolve(ctx, &Launch::cwd());
        let block = ctx.env.rex_block.as_deref().unwrap_or_default();
        let agent = SideAgent {
            id: request
                .file
                .file_stem()
                .map(|id| id.to_string_lossy().into_owned())
                .unwrap_or_default(),
            role: role.name().to_owned(),
            block: block.to_owned(),
            pane: Self::pane(ctx, block),
            cwd: request.cwd.unwrap_or(&ctx.root).display().to_string(),
            trigger: request.trigger.map(str::to_owned),
            close_on_apply: std::env::var_os(Self::CLOSE_ON_APPLY).is_some(),
            agent: settings.kind.name().to_owned(),
            model: settings.named.model.clone(),
            effort: settings.named.effort.clone(),
            defaults: Some(settings.defaults_of(&started)),
            session_file: None,
            process: Claim::process(std::process::id()),
        };
        let is_kept = role != Role::Ask && !request.is_transient && !block.is_empty();
        if is_kept {
            Self::forget_closed(session, ctx);
            Self::record(ctx, &agent)?;
        }
        let start = Start::New {
            message: Some(&text),
        };
        Self::launch(
            session,
            ctx,
            role,
            settings.kind,
            &agent,
            &started,
            start,
            is_kept,
        )
    }

    /// Reopens the agent `block`, this pane, had when Rex stopped, on its conversation. Its pane
    /// closes when it is quit; an agent that failed leaves its error to read.
    pub(super) fn reopen(
        session: &Session,
        ctx: &Ctx<'_>,
        block: &str,
        flags: ModelFlags<'_>,
    ) -> Result<ExitCode, Failure> {
        let (claim, state) = Claim::once_ended(ctx, |state| {
            let agent = state.side_agent_in(block);
            agent.map(|agent| agent.process).into_iter().collect()
        })?;
        let old = state
            .side_agent_in(block)
            .ok_or_else(|| Failure::new(1, "the agent of this pane has ended"))?;
        if !Path::new(&old.cwd).is_dir() {
            return Err(Failure::new(1, format!("its folder {} is gone", old.cwd)));
        }
        let role = Self::role(&old.role)?;
        let kind =
            AgentKind::recorded(Some(&old.agent)).map_err(|e| Failure::new(1, e.to_string()))?;
        flags.check(kind, None)?;
        let settings = StartSettings::recorded(
            &session.config,
            kind,
            role.name(),
            flags.or(old.model.as_deref(), old.effort.as_deref()),
            old.defaults.as_ref(),
        );
        let agent = SideAgent {
            model: settings.named.model.clone(),
            effort: settings.named.effort.clone(),
            process: Claim::process(std::process::id()),
            ..old.clone()
        };
        Self::record(ctx, &agent)?;
        // Rex may have announced the pane as closed when it stopped.
        if let Some(pane) = &agent.pane {
            ctx.queue(Op::PaneOpened { pane: pane.clone() })?;
        }
        drop(claim);
        LayoutExec::close_left(ctx, block, |pane| ctx.is_left_shell(&pane.block))?;
        let started = settings.resolve(ctx, &Launch::cwd());
        let resumed = agent
            .session_file
            .as_deref()
            .filter(|file| Path::new(file).is_file());
        // Without a session yet, it starts over from its request.
        let text = match resumed {
            Some(_) => String::new(),
            None => Self::text(role, &AgentPane::request_file(ctx, &agent.id))?,
        };
        let start = match resumed {
            Some(session_file) => Start::Resume {
                session_file,
                message: None,
            },
            None => Start::New {
                message: Some(&text),
            },
        };
        let code = Self::launch(session, ctx, role, kind, &agent, &started, start, true)?;
        if code == ExitCode::SUCCESS {
            if let Some(pane) = &agent.pane {
                ctx.queue(Op::PaneClosed {
                    pane_id: pane.pane_id.clone(),
                })?;
                Host::equalize_later(ctx, &pane.anchor);
            }
            ctx.rex.block_close(block)?;
        }
        Ok(code)
    }

    /// `is_kept`: recorded until it is quit. One that fails, or that Rex stops, stays recorded.
    #[allow(clippy::too_many_arguments)]
    fn launch(
        session: &Session,
        ctx: &Ctx<'_>,
        role: Role,
        kind: AgentKind,
        agent: &SideAgent,
        started: &ModelArgs,
        start: Start<'_>,
        is_kept: bool,
    ) -> Result<ExitCode, Failure> {
        let extra = match role {
            Role::Dashboard => super::dashboard::agent_context(session),
            _ => String::new(),
        };
        let argv = Launch::argv(session, ctx, kind, role, false, "", started, &extra, start)?;
        // The setup agent's subagents and services open in the master's grid; an ask or
        // dashboard agent's in its own tab.
        let anchor = match role {
            Role::Setup => std::env::var(Self::MASTER_BLOCK)
                .ok()
                .or_else(|| agent.pane.as_ref().map(|pane| pane.anchor.clone()))
                .unwrap_or_default(),
            _ => agent.block.clone(),
        };
        let mut vars = Launch::caller_vars(session, ctx, role, false);
        vars.push(("REXOMP_ANCHOR_BLOCK", anchor));
        if agent.close_on_apply {
            vars.push((Self::CLOSE_ON_APPLY, "1".to_owned()));
        }
        vars.extend(agent.trigger.clone().map(|id| ("REXOMP_TRIGGER", id)));
        let cwd = Path::new(&agent.cwd);
        if role == Role::Ask {
            // `rexomp report` names the ask by its request id, so the master can read the request.
            vars.push(("REXOMP_ASK", agent.id.clone()));
            return Err(Launch::exec(ctx, argv, cwd, role, &vars));
        }
        let code = Launch::run(ctx, argv, cwd, role, &vars, |pid| {
            if is_kept {
                // Its own pid from here on: it could outlive this process. And its row, which
                // whoever opened the pane may have written only now.
                let _ = Self::record(
                    ctx,
                    &SideAgent {
                        process: Claim::process(pid),
                        pane: agent.pane.clone().or_else(|| Self::pane(ctx, &agent.block)),
                        ..agent.clone()
                    },
                );
            }
        })?;
        if is_kept && code == ExitCode::SUCCESS {
            ctx.queue(Op::SideAgentEnded {
                id: agent.id.clone(),
            })?;
        }
        Ok(code)
    }

    fn record(ctx: &Ctx<'_>, agent: &SideAgent) -> Result<(), Failure> {
        ctx.queue(Op::SideAgentStarted {
            agent: Box::new(agent.clone()),
        })
    }

    /// Forgets the agents that ended with their pane: closing one kills this command too.
    fn forget_closed(session: &Session, ctx: &Ctx<'_>) {
        let rex = RexCli::new(session.config.timeouts().rex);
        for agent in ctx.state().map(|s| s.side_agents).unwrap_or_default() {
            if !Claim::runs(&agent.process) && rex.block_gone(&agent.block) {
                let _ = ctx.queue(Op::SideAgentEnded { id: agent.id });
            }
        }
    }

    /// The row of `block`, a pane beside another agent.
    fn pane(ctx: &Ctx<'_>, block: &str) -> Option<Pane> {
        let panes = ctx.state().ok()?.panes;
        panes.into_iter().find(|pane| pane.block == block)
    }

    fn role(name: &str) -> Result<Role, Failure> {
        [Role::Ask, Role::Setup, Role::Dashboard, Role::Trigger]
            .into_iter()
            .find(|role| role.name() == name)
            .ok_or_else(|| Failure::new(1, format!("unknown agent role {name}")))
    }

    fn text(role: Role, file: &Path) -> Result<String, Failure> {
        let text = std::fs::read_to_string(file)
            .map_err(|e| Failure::new(1, format!("{}: {e}", file.display())))?;
        Ok(match (role, text.trim().is_empty()) {
            (Role::Setup, true) => {
                "No request: detect what can be set up and propose it.".to_owned()
            }
            (Role::Dashboard, true) => {
                "No request: look at the dashboard and its sources, and propose three useful changes.".to_owned()
            }
            _ => text,
        })
    }
}
