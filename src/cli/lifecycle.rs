//! `rexomp spawn|wrap|respawn|ls|rename|init-wait|reinit|sync-main` (§7–§9) and the pane
//! commands they open (`_run rexomp_tab`, `_init-run`), hidden from help.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Subcommand;
use rexomp_agent::prompt::Role;
use rexomp_agent::{AgentKind, Start};
use rexomp_client::agent::{ModelFlags, StartSettings};
use rexomp_client::layout::LayoutExec;
use rexomp_client::lifecycle::claim::Claim;
use rexomp_client::lifecycle::init::{Init, InitFiles, InitRunner};
use rexomp_client::lifecycle::ls::{LsCommand, PrCache};
use rexomp_client::lifecycle::message::MessageCommand;
use rexomp_client::lifecycle::rename::RenameCommand;
use rexomp_client::lifecycle::respawn::RespawnCommand;
use rexomp_client::lifecycle::sync_main::SyncMainCommand;
use rexomp_client::lifecycle::wrap::{WrapArgs, WrapCommand};
use rexomp_client::lifecycle::{Console, Ctx, Failure, TabFiles};
use rexomp_core::session::{Session, Spawn};
use rexomp_domain::ops::Op;
use rexomp_domain::ports::{BlockPlace, PrState};
use rexomp_domain::state::{AgentDefaults, RexompTabStatus, TabPr};
use rexomp_domain::wrap::WrapResult;

use super::attachments::Attachments;
use super::master::{Launch, Launched, MasterCli, Opening};
use super::shared::Shared;
use super::side_agent::{Request, SideAgentCli};

// No doc comment: clap would show it as the description of `rexomp` itself.
#[derive(clap::Args)]
pub struct MasterArgs {
    /// The coding agent of this new master only; default: `agent.master`, else `agent.kind`.
    #[arg(long, value_parser = AgentKind::NAMES)]
    pub agent: Option<String>,
    /// A model of that agent, for this new master only.
    #[arg(long)]
    pub model: Option<String>,
    /// A reasoning effort of that agent, for this new master only.
    #[arg(long)]
    pub effort: Option<String>,
}

impl MasterArgs {
    pub fn given(&self) -> bool {
        self.agent.is_some() || self.model.is_some() || self.effort.is_some()
    }
}

#[derive(Subcommand)]
pub enum LifecycleCommand {
    /// Start a rexompTab: a worktree and branch, a Rex tab running its agent, and the project's
    /// init beside it. Run it in the master's pane, or with --parent in a rexompTab's pane.
    Spawn {
        slug: String,
        /// The brief the rexompTab starts from.
        #[arg(long)]
        brief: PathBuf,
        /// Default: `spawn.branch_template` (`{slug}`).
        #[arg(long)]
        branch: Option<String>,
        /// Feat, Fix, Chore, Refactor, Docs, Test or Perf; default from the branch prefix, else Chore.
        #[arg(long = "type")]
        kind: Option<String>,
        #[arg(long)]
        title: Option<String>,
        /// A model of the agent that runs the tab.
        #[arg(long)]
        model: Option<String>,
        /// A reasoning effort of the agent that runs the tab.
        #[arg(long)]
        effort: Option<String>,
        /// The coding agent of this tab; default: `agent.child_tab` for a child, else
        /// `agent.rexomp_tab`, else `agent.kind`.
        #[arg(long, value_parser = AgentKind::NAMES)]
        agent: Option<String>,
        /// The URL of the issue or ticket the rexompTab works on, opened by its Open ticket button.
        #[arg(long)]
        issue: Option<String>,
        /// Start from this branch (local or on origin) instead of the default base.
        #[arg(long)]
        base: Option<String>,
        /// Spawn a child of this rexompTab ($REXOMP_SLUG); needs --yes, given once the user approved.
        #[arg(long)]
        parent: bool,
        #[arg(long)]
        yes: bool,
    },
    /// Finish a rexompTab: checks, then remove its worktree and branch, record it, ping the master
    /// (a child: its parent) and close its tab; a parent wraps its active children with it.
    /// Exit 2: something to resolve with the user; 3: finished with failed steps.
    Wrap {
        #[arg(long)]
        result: Option<WrapResult>,
        /// Finish the wrap of this rexompTab from anywhere, e.g. the main checkout.
        #[arg(long)]
        slug: Option<String>,
    },
    /// Reopen rexompTabs' tabs in their worktrees, resuming their sessions, with the agent, model
    /// and effort they were started with.
    Respawn {
        #[arg(required = true)]
        slugs: Vec<String>,
        /// Another model of that agent, from now on.
        #[arg(long)]
        model: Option<String>,
        /// Another reasoning effort of that agent, from now on.
        #[arg(long)]
        effort: Option<String>,
    },
    /// List rexompTabs: name, branch, status, pane, PR (cached), worktree; children under their parent.
    Ls,
    /// To whoever is above: from a child rexompTab, a message to its parent's inbox (PR opened or
    /// merged, blocked, question, plan change); from an ask agent, work handed over to the master.
    Report {
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// From a parent rexompTab: send a message to one of its children's inbox; from the master, to
    /// any active rexompTab's.
    Tell {
        child: String,
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Open dinoculus, the review app, on a rexompTab (slug or worktree path) or a GitHub PR URL;
    /// default: this rexompTab, else the one holding the current directory.
    /// Without dinoculus on PATH, opens the PR's files page in the browser or the worktree in the editor.
    /// `--diff` picks the diff shown first when the worktree's branch has an open PR.
    Review {
        target: Option<String>,
        #[arg(long)]
        diff: Option<super::review::SelectedDiff>,
    },
    /// Rename this rexompTab's tab (rexompTab pane only).
    Rename {
        #[arg(long = "type")]
        kind: Option<String>,
        #[arg(long)]
        title: Option<String>,
    },
    /// Wait for this rexompTab's init and print its result; exits with the init's code.
    InitWait,
    /// Stop a rexompTab's init (INT, TERM, KILL) and run it again.
    Reinit { slug: Option<String> },
    /// Fetch, then fast-forward the main checkout if it is clean and on the default branch.
    SyncMain,
    /// Start a fresh master in this Rex pane.
    Master {
        #[command(flatten)]
        args: MasterArgs,
        #[arg(long, hide = true, value_parser = agent_defaults)]
        defaults: Option<AgentDefaults>,
    },
    /// Start a master resuming the session this pane had, else the latest one no other master has
    /// open (a new Rex session outside Rex), with the agent, model and effort it was started with.
    /// In the pane of an ask, dashboard, trigger or setup agent that Rex stopped, that agent instead.
    Resume {
        /// Another model of that agent, from now on.
        #[arg(long)]
        model: Option<String>,
        /// Another reasoning effort of that agent, from now on.
        #[arg(long)]
        effort: Option<String>,
    },
    /// Open an agent in its own tab that answers or acts on the main checkout without changing
    /// code (master only); the text comes from the arguments or stdin.
    Ask {
        /// A model of the agent that answers.
        #[arg(long)]
        model: Option<String>,
        /// The coding agent that answers; default: `agent.ask`, else `agent.kind`.
        #[arg(long, value_parser = AgentKind::NAMES)]
        agent: Option<String>,
        #[arg(last = true)]
        text: Vec<String>,
    },
    /// Set up rexomp with an agent (your name, language, models, init and deploy scripts);
    /// `setup detect` prints what it can offer.
    #[command(args_conflicts_with_subcommands = true)]
    Setup {
        #[command(subcommand)]
        command: Option<SetupCommand>,
        #[arg(long)]
        model: Option<String>,
        /// Read the request from stdin.
        #[arg(long)]
        stdin: bool,
        #[arg(last = true)]
        text: Vec<String>,
    },
    /// The dashboard and Work pane, and the commands that edit them (`/rx-dashboard`).
    Dashboard {
        #[command(subcommand)]
        command: super::dashboard::DashboardCommand,
    },
    #[command(
        about = "Go through rexomp's settings and dashboard templates, resuming where you left off; --new: only what is new since you last did."
    )]
    Onboard {
        #[arg(
            long,
            help = "Only the settings and templates new since you last went through it."
        )]
        new: bool,
        #[arg(
            long,
            conflicts_with_all = ["new", "pane"],
            help = "Mark what is new as seen, without going through it."
        )]
        dismiss: bool,
        #[arg(long, help = "Open it in a pane beside the master and return at once.")]
        pane: bool,
        #[arg(
            long,
            requires = "pane",
            help = "Zoom the pane to fill its Rex window."
        )]
        zoom: bool,
        #[arg(
            long,
            value_parser = ["settings", "templates", "theme"],
            conflicts_with = "dismiss",
            help = "Open on this step, even when it is done."
        )]
        step: Option<String>,
    },
    #[command(name = "_run-agent", hide = true)]
    RunAgent {
        role: String,
        file: PathBuf,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        agent: Option<String>,
        #[arg(long)]
        cwd: Option<PathBuf>,
        #[arg(long)]
        trigger: Option<String>,
        /// Not recorded: a new master opens another one as long as it is needed.
        #[arg(long)]
        transient: bool,
    },
    #[command(name = "_ext", hide = true)]
    Ext { method: String, params: String },
    #[command(name = "_run", hide = true)]
    Run {
        role: String,
        slug: String,
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        effort: Option<String>,
        #[arg(long)]
        respawn: bool,
    },
    #[command(name = "_init-run", hide = true)]
    InitRun { slug: String },
    #[command(name = "_ready-prepare", hide = true)]
    ReadyPrepare,
    #[command(name = "_pr-refresh", hide = true)]
    PrRefresh,
    #[command(name = "_review-load", hide = true)]
    ReviewLoad {
        target: String,
        #[arg(long)]
        diff: Option<super::review::SelectedDiff>,
    },
    #[command(name = "_review-run", hide = true)]
    ReviewRun {
        target: String,
        #[arg(long)]
        diff: Option<super::review::SelectedDiff>,
    },
    #[command(name = "_review-submit", hide = true)]
    ReviewSubmit { target: String },
}

#[derive(Subcommand)]
pub enum SetupCommand {
    /// What can be set up: Zed tasks, package managers, `.env` files, omp model roles, and what
    /// rexomp has now.
    Detect {
        #[arg(long)]
        json: bool,
    },
}

fn agent_defaults(json: &str) -> Result<AgentDefaults, serde_json::Error> {
    serde_json::from_str(json)
}

/// The CLI's console: stdout and stderr.
pub struct Terminal;

impl Console for Terminal {
    fn out(&mut self, line: &str) {
        println!("{line}");
    }
    fn warn(&mut self, line: &str) {
        eprintln!("{line}");
    }
}

/// `rexomp` without a command.
pub fn launch(args: &MasterArgs) -> ExitCode {
    let result = Shared::session().and_then(|session| {
        let ctx = session.ctx()?;
        MasterCli::launch(&session, &ctx, Opening::fresh(args, None), &mut Terminal)
    });
    match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("rexomp: {}", error.message);
            ExitCode::from(error.code)
        }
    }
}

pub fn run(command: LifecycleCommand) -> ExitCode {
    let session = match Shared::session() {
        Ok(session) => session,
        Err(error) => return Shared::fail(error),
    };
    let ctx = match session.ctx() {
        Ok(ctx) => ctx,
        Err(error) => return Shared::fail(error),
    };
    let console = &mut Terminal;
    let queues = matches!(
        command,
        LifecycleCommand::Spawn { .. }
            | LifecycleCommand::Wrap { .. }
            | LifecycleCommand::Respawn { .. }
            | LifecycleCommand::Rename { .. }
            | LifecycleCommand::Reinit { .. }
            | LifecycleCommand::Ext { .. }
            | LifecycleCommand::Report { .. }
            | LifecycleCommand::Tell { .. }
    );
    let result = match command {
        LifecycleCommand::Spawn {
            slug,
            brief,
            branch,
            kind,
            title,
            model,
            effort,
            agent,
            issue,
            base,
            parent,
            yes,
        } => {
            let flags = ModelFlags {
                model: model.as_deref(),
                effort: effort.as_deref(),
            };
            StartSettings::choose(
                &session.config,
                Role::RexompTab.settings(parent),
                agent.as_deref(),
                flags,
            )
            .and_then(|start| {
                session.spawn(
                    &ctx,
                    &Spawn {
                        slug: &slug,
                        brief: &brief,
                        hand_over: &|text| Attachments::hand_over(ctx.dir, text),
                        branch: branch.as_deref(),
                        kind: kind.as_deref(),
                        title: title.as_deref(),
                        start,
                        issue: issue.as_deref(),
                        base: base.as_deref(),
                        parent,
                        yes,
                    },
                    console,
                )
            })
            .map(|()| ExitCode::SUCCESS)
        }
        LifecycleCommand::Wrap { result, slug } => {
            let args = WrapArgs {
                result,
                slug: slug.as_deref(),
            };
            WrapCommand::run(&ctx, &args, console).map(|outcome| ExitCode::from(outcome.code()))
        }
        LifecycleCommand::Respawn {
            slugs,
            model,
            effort,
        } => {
            let flags = ModelFlags {
                model: model.as_deref(),
                effort: effort.as_deref(),
            };
            RespawnCommand::run(&ctx, &slugs, flags, console).map(|all| {
                if all {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            })
        }
        LifecycleCommand::Ls => ls(&ctx, console),
        LifecycleCommand::Report { text } => Attachments::report(ctx.dir, text.join(" "), console)
            .and_then(|text| MessageCommand::report(&ctx, &text, console))
            .map(|()| ExitCode::SUCCESS),
        LifecycleCommand::Tell { child, text } => Attachments::hand_over(ctx.dir, text.join(" "))
            .and_then(|text| MessageCommand::tell(&ctx, &child, &text, console))
            .map(|()| ExitCode::SUCCESS),
        LifecycleCommand::Review { target, diff } => {
            super::review::open(&ctx, &session.config, target, diff, console)
        }
        LifecycleCommand::Rename { kind, title } => {
            RenameCommand::run(&ctx, kind.as_deref(), title.as_deref(), console)
                .map(|()| ExitCode::SUCCESS)
        }
        LifecycleCommand::InitWait => match ctx.env.slug.clone() {
            Some(slug) if ctx.env.role.as_deref() == Some("rexomp_tab") => {
                Init::wait(&ctx, &slug, console)
                    .map(|code| ExitCode::from(u8::try_from(code).unwrap_or(1)))
            }
            _ => Err(Failure::new(1, "init-wait runs in a rexompTab's pane")),
        },
        LifecycleCommand::Reinit { slug } => match slug.or_else(|| ctx.env.slug.clone()) {
            Some(slug) => Init::restart(&ctx, &slug, console).map(|()| ExitCode::SUCCESS),
            None => Err(Failure::new(1, "pass the rexompTab's slug")),
        },
        LifecycleCommand::SyncMain => {
            SyncMainCommand::run(&ctx, console).map(|_| ExitCode::SUCCESS)
        }
        LifecycleCommand::Run {
            role,
            slug,
            model,
            effort,
            respawn,
        } => {
            let flags = ModelFlags {
                model: model.as_deref(),
                effort: effort.as_deref(),
            };
            if role == "rexomp_tab" {
                run_rexomp_tab(&session, &ctx, &slug, flags, respawn, None)
            } else {
                Err(Failure::new(1, format!("unknown role {role}")))
            }
        }
        LifecycleCommand::InitRun { slug } => init_run(&ctx, &slug),
        LifecycleCommand::ReadyPrepare => session.prepare_ready(&ctx).map(|()| ExitCode::SUCCESS),
        LifecycleCommand::Master { args, defaults } => {
            MasterCli::master(&session, &ctx, Opening::fresh(&args, defaults.as_ref()))
        }
        LifecycleCommand::Resume { model, effort } => MasterCli::launch(
            &session,
            &ctx,
            Opening::Resume {
                flags: ModelFlags {
                    model: model.as_deref(),
                    effort: effort.as_deref(),
                },
            },
            console,
        ),
        LifecycleCommand::Ask { model, agent, text } => MasterCli::ask(
            &session,
            &ctx,
            model.as_deref(),
            agent.as_deref(),
            text,
            console,
        ),
        LifecycleCommand::Setup {
            command: Some(SetupCommand::Detect { json }),
            ..
        } => MasterCli::detect(&session, &ctx, json),
        LifecycleCommand::Setup {
            command: None,
            model,
            stdin,
            text,
        } => MasterCli::setup(&session, &ctx, model.as_deref(), text, stdin, console),
        LifecycleCommand::Dashboard { command } => {
            super::dashboard::run(&session, &ctx, command, console)
        }
        LifecycleCommand::Onboard {
            new,
            dismiss,
            pane,
            zoom,
            step,
        } => {
            super::onboard::OnboardCli::run(&session, &ctx, new, dismiss, pane, zoom, step, console)
        }
        LifecycleCommand::RunAgent {
            role,
            file,
            model,
            agent,
            cwd,
            trigger,
            transient,
        } => SideAgentCli::run(
            &session,
            &ctx,
            &Request {
                role: &role,
                file: &file,
                model: model.as_deref(),
                agent: agent.as_deref(),
                cwd: cwd.as_deref(),
                trigger: trigger.as_deref(),
                is_transient: transient,
            },
        ),
        LifecycleCommand::Ext { method, params } => MasterCli::ext(&ctx, &method, &params),
        LifecycleCommand::PrRefresh => pr_refresh(&ctx),
        LifecycleCommand::ReviewLoad { target, diff } => super::review::load(
            &session.git,
            &session.gh,
            &ctx,
            &target,
            diff,
            &session.config.user().language,
            console,
        ),
        LifecycleCommand::ReviewRun { target, diff } => {
            super::review::run(&ctx, &target, diff, console)
        }
        LifecycleCommand::ReviewSubmit { target } => {
            super::review::submit(&session.git, &session.gh, &ctx, &target, console)
        }
    };
    let code = match result {
        Ok(code) => code,
        Err(error) => {
            eprintln!("rexomp: {}", error.message);
            ExitCode::from(error.code)
        }
    };
    if queues {
        // The intents are already durable; the core only applies them sooner.
        let _ = Shared::nudge_core(&session.dir);
    }
    code
}

/// Cached PRs, refreshed in the background when older than a minute so `ls` never waits on gh.
fn ls(ctx: &Ctx<'_>, console: &mut dyn Console) -> Result<ExitCode, Failure> {
    let prs = PrCache::read_or_refresh(ctx.dir, &ctx.env.bin, &ctx.root);
    LsCommand::run(ctx, &prs, console)?;
    Ok(ExitCode::SUCCESS)
}

/// One at a time: a second helper leaves at once. The cache is rewritten first, so callers
/// stop spawning helpers while this one runs.
fn pr_refresh(ctx: &Ctx<'_>) -> Result<ExitCode, Failure> {
    let Some(_lock) = PrCache::refresh_lock(ctx.dir).map_err(|e| Failure::new(1, e.to_string()))?
    else {
        return Ok(ExitCode::SUCCESS);
    };
    let mut prs = PrCache::read(ctx.dir).0;
    PrCache::write(ctx.dir, &prs)?;
    let state = ctx.state()?;
    let since = ctx.now().saturating_sub(7 * 24 * 3_600_000);
    let worktrees = ctx.git.worktrees(&ctx.root).unwrap_or_default();
    // An in-place tab's checkout is on the user's branch, never its own PR.
    let tabs: Vec<_> = state
        .rexomp_tabs
        .iter()
        .filter(|w| !w.in_place)
        .filter(|w| {
            w.status != RexompTabStatus::Wrapped || w.wrapped_at.is_some_and(|at| at >= since)
        })
        .map(|w| (w, w.current_branch(&worktrees)))
        .collect();
    let branches: Vec<&str> = tabs
        .iter()
        .filter(|(w, branch)| match prs.get(*branch) {
            Some(Some(pr)) => pr.state == PrState::Open,
            _ => w.status != RexompTabStatus::Wrapped,
        })
        .map(|(_, branch)| *branch)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let found: BTreeMap<&str, _> = ctx
        .gh
        .prs_by_branch(&ctx.root, &branches)
        .map(|mut all| {
            branches
                .iter()
                .map(|branch| (*branch, all.remove(*branch)))
                .collect()
        })
        .unwrap_or_default();
    let kept: BTreeSet<&str> = state
        .rexomp_tabs
        .iter()
        .filter(|w| !w.in_place)
        .map(|w| w.current_branch(&worktrees))
        .collect();
    prs.retain(|branch, _| kept.contains(branch.as_str()));
    prs.extend(
        found
            .iter()
            .map(|(branch, pr)| ((*branch).to_owned(), pr.clone())),
    );
    PrCache::write(ctx.dir, &prs)?;
    tabs.iter()
        .filter(|(w, _)| w.status != RexompTabStatus::Wrapped)
        .filter_map(|(w, branch)| {
            found
                .get(branch)?
                .as_ref()
                .filter(|pr| !pr.url.is_empty())
                .map(|pr| {
                    (
                        w,
                        TabPr {
                            number: pr.number,
                            url: pr.url.clone(),
                        },
                    )
                })
        })
        .filter(|(w, pr)| w.pr.as_ref() != Some(pr))
        .try_for_each(|(w, pr)| {
            ctx.queue(Op::RexompTabPr {
                slug: w.slug.clone(),
                pr,
            })
        })?;
    Ok(ExitCode::SUCCESS)
}

/// The rexompTab pane's process: renders the prompt and runs the agent (or the test hook).
/// `restored`: its pane, when Rex brought it back.
pub(super) fn run_rexomp_tab(
    session: &Session,
    ctx: &Ctx<'_>,
    slug: &str,
    flags: ModelFlags<'_>,
    respawn: bool,
    restored: Option<&BlockPlace>,
) -> Result<ExitCode, Failure> {
    let rexomp_tab = Claim::tab(ctx, slug, restored)?;
    if let Some(place) = restored {
        LayoutExec::close_left(ctx, &place.block.block_id, |_| true)?;
    }
    let state = ctx.state()?;
    let bin = ctx
        .env
        .bin
        .file_name()
        .map_or_else(|| "rexomp".into(), |n| n.to_string_lossy().into_owned());
    let brief_path = TabFiles::brief(&rexomp_tab);
    let get = format!("`{bin} memory get {brief_path}`");
    let resume = rexomp_tab
        .session_file
        .as_deref()
        .filter(|file| respawn && Path::new(file).is_file());
    let (sep, note) = if respawn && resume.is_none() {
        ("\n\n", RESPAWN_NOTE)
    } else {
        ("", "")
    };
    let brief = match state.memory.get(&brief_path) {
        Some(text) => {
            format!("Your brief (re-read it any time with {get}):\n\n{text}{sep}{note}")
        }
        None => format!(
            "Read your brief with {get} first, then start. If it finds nothing, ask the user for your brief.{sep}{note}"
        ),
    };
    let silent = session.config.respawn_note() != "message";
    let (start, quiet_note) = start_args(&brief, resume, respawn, silent);
    let kind = AgentKind::recorded(rexomp_tab.agent.as_deref())
        .map_err(|error| Failure::new(1, format!("{slug}: {error}")))?;
    let child = rexomp_tab.parent.is_some();
    let started = StartSettings::recorded(
        &session.config,
        kind,
        Role::RexompTab.settings(child),
        flags,
        rexomp_tab.defaults.as_ref(),
    )
    .resolve(ctx, &Launch::cwd());
    let Launched { argv, mut vars } = Launch::start(
        session,
        ctx,
        kind,
        Role::RexompTab,
        child,
        slug,
        &started,
        "",
        start,
    )?;
    let work_band = session.config.work_band();
    if let (true, Some(block)) = (work_band, ctx.env.rex_block.as_deref()) {
        Launch::band(ctx, block, &["--view", "rexomp_tab", "--slug", slug]);
    }
    // A tab delivers its own inbox (§7.7) like a master: same `inbox.on_open`.
    let on_open = session.config.inbox_on_open();
    vars.extend([
        ("REXOMP_SLUG", slug.to_owned()),
        ("REXOMP_INBOX_ON_OPEN", on_open),
    ]);
    if !rexomp_tab.in_place {
        vars.push(("REXOMP_WORKTREE_PATH", rexomp_tab.worktree.clone()));
    }
    if let Some(parent) = &rexomp_tab.parent {
        vars.push(("REXOMP_PARENT", parent.clone()));
    }
    if let Some(note) = quiet_note {
        vars.push(("REXOMP_RESPAWN_NOTE", note));
    }
    Launch::run(
        ctx,
        argv,
        Path::new(&rexomp_tab.worktree),
        Role::RexompTab,
        &vars,
        // Its own pid from here on: it could outlive this process.
        |pid| {
            let _ = Claim::record(ctx, slug, pid);
        },
    )
}

const RESPAWN_NOTE: &str =
    "rexomp: your tab was reopened (respawn). Continue where you left off; check git status first.";

/// How a rexompTab's agent starts: a spawn sends the brief (that is the task); a respawn resumes its
/// session without a first message, the note joining its context silently
/// (`rexomp_tab.respawn_note = "message"` sends it instead, which starts a turn).
fn start_args<'a>(
    brief: &'a str,
    resume: Option<&'a str>,
    respawn: bool,
    silent: bool,
) -> (Start<'a>, Option<String>) {
    match (respawn, resume) {
        (true, Some(session_file)) if silent => (
            Start::Resume {
                session_file,
                message: None,
            },
            Some(RESPAWN_NOTE.to_owned()),
        ),
        (true, Some(session_file)) => (
            Start::Resume {
                session_file,
                message: Some(RESPAWN_NOTE),
            },
            None,
        ),
        // No session to resume: the agent starts over from its brief.
        (true, None) | (false, _) => (
            Start::New {
                message: Some(brief),
            },
            None,
        ),
    }
}

/// The Init pane's process.
fn init_run(ctx: &Ctx<'_>, slug: &str) -> Result<ExitCode, Failure> {
    let state = ctx.state()?;
    let rexomp_tab = ctx.rexomp_tab(&state, slug)?;
    let files = InitFiles::at(ctx.dir.path(), slug);
    if files.meta().commands.is_empty() {
        return Err(Failure::new(1, format!("no init for {}", ctx.project)));
    }
    let env = Init::env(ctx, &rexomp_tab);
    InitRunner::run(&files, Path::new(&rexomp_tab.worktree), &env)
        .map_err(|e| Failure::new(1, format!("init runner: {e}")))?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rexomp_agent::omp::Omp;
    use rexomp_agent::prompt::Role;
    use rexomp_agent::{Agent, Launch, Start};

    use super::{RESPAWN_NOTE, start_args};

    fn argv(start: Start<'_>) -> Vec<String> {
        Omp.argv(&Launch {
            role: Role::RexompTab,
            package: Path::new("/pkg"),
            prompt: Path::new("/prompt.md"),
            model: None,
            effort: None,
            unattended: false,
            native_subagents: true,
            natives: None,
            start,
        })
        .split_off(5)
    }

    #[test]
    fn a_respawn_resumes_without_a_first_message_unless_configured() {
        let (start, note) = start_args("brief", Some("/s.jsonl"), true, true);
        assert_eq!(argv(start), ["--resume", "/s.jsonl"]);
        assert_eq!(note.as_deref(), Some(RESPAWN_NOTE));
        let (start, note) = start_args("brief", Some("/s.jsonl"), true, false);
        assert_eq!(argv(start), ["--resume", "/s.jsonl", "--", RESPAWN_NOTE]);
        assert_eq!(note, None);
    }

    #[test]
    fn a_spawn_sends_the_brief_and_a_respawn_without_a_session_starts_over_from_it() {
        let (start, note) = start_args("brief", None, false, true);
        assert_eq!(
            (argv(start), note),
            (vec!["--".to_owned(), "brief".to_owned()], None)
        );
        let restart = format!("brief\n\n{RESPAWN_NOTE}");
        let (start, note) = start_args(&restart, None, true, true);
        let args = argv(start);
        assert_eq!(args[0], "--");
        assert!(args[1].starts_with("brief\n\nrexomp: your tab was reopened"));
        assert_eq!(note, None);
    }
}
