//! `rexomp spawn|wrap|respawn|ls|rename|init-wait|reinit|sync-main` (§7–§9) and the pane
//! commands they open (`_run rexomp_tab`, `_init-run`), hidden from help.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Subcommand;
use rexomp_client::core::CoreProcess;
use rexomp_client::lifecycle::init::{Init, InitFiles, InitRunner};
use rexomp_client::lifecycle::ls::{LsCommand, PrCache};
use rexomp_client::lifecycle::message::MessageCommand;
use rexomp_client::lifecycle::rename::RenameCommand;
use rexomp_client::lifecycle::respawn::RespawnCommand;
use rexomp_client::lifecycle::spawn::{SpawnArgs, SpawnCommand};
use rexomp_client::lifecycle::sync_main::SyncMainCommand;
use rexomp_client::lifecycle::wrap::{WrapArgs, WrapCommand};
use rexomp_client::lifecycle::{Console, Ctx, Env, Failure, TabFiles};
use rexomp_client::plugins::{ClientPlugins, LocalServices, Where};
use rexomp_config::{Config, Loader, Sources, Value};
use rexomp_domain::layout::{Layout, SubagentLayout};
use rexomp_domain::state::RexompTabStatus;
use rexomp_domain::wrap::WrapResult;
use rexomp_exec::Detached;
use rexomp_gh::GhCli;
use rexomp_git::{GitCli, GitDeadlines};
use rexomp_memory::Kit;
use rexomp_omp::prompt::Role;
use rexomp_plugin::host::Plugins;
use rexomp_rex::RexCli;
use rexomp_store::clock::SystemClock;
use rexomp_store::overlay::Overlay;
use rexomp_store::paths::{Project, StateDir};

use super::master::{Launch, MasterCli};
use super::shared::Shared;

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
        #[arg(long)]
        model: Option<String>,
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
    /// Reopen rexompTabs' tabs in their worktrees, resuming their sessions.
    Respawn {
        #[arg(required = true)]
        slugs: Vec<String>,
        #[arg(long)]
        model: Option<String>,
    },
    /// List rexompTabs: name, branch, status, pane, PR (cached), worktree; children under their parent.
    Ls,
    /// To whoever is above: from a child rexompTab, a message to its parent's inbox (PR opened or
    /// merged, blocked, question, plan change); from an ask agent, work handed over to the master.
    Report {
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// From a parent rexompTab: send a message to one of its children's inbox.
    Tell {
        child: String,
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Open dinoculus, the review app, on a rexompTab (slug or worktree path) or a GitHub PR URL;
    /// default: this rexompTab, else the one holding the current directory.
    /// Without dinoculus on PATH, opens the PR's files page in the browser or the worktree in the editor.
    Review { target: Option<String> },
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
        #[arg(long)]
        model: Option<String>,
    },
    /// Start a master resuming the latest master session (a new Rex session outside Rex).
    Resume {
        #[arg(long)]
        model: Option<String>,
    },
    /// Open an agent in its own tab that answers or acts on the main checkout without changing
    /// code (master only); the text comes from the arguments or stdin.
    Ask {
        #[arg(long)]
        model: Option<String>,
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
        respawn: bool,
    },
    #[command(name = "_init-run", hide = true)]
    InitRun { slug: String },
    #[command(name = "_pr-refresh", hide = true)]
    PrRefresh,
    #[command(name = "_review-load", hide = true)]
    ReviewLoad { target: String },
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

/// What a lifecycle command runs with: the project, its config and the ports.
pub(super) struct Session {
    pub(super) dir: StateDir,
    pub(super) root: PathBuf,
    pub(super) project: String,
    pub(super) config: Config,
    pub(super) home: Option<PathBuf>,
    pub(super) config_home: PathBuf,
    /// Built-ins here, external plugins through the core while it is up (§16.6).
    pub(super) plugins: Arc<Plugins>,
    pub(super) plugin_services: Arc<LocalServices>,
    pub(super) git: GitCli,
    pub(super) gh: GhCli,
    rex: RexCli,
}

impl Session {
    /// Works from a deleted cwd: `REXOMP_STATE` and `REXOMP_ROOT_PATH` (set in every pane) or
    /// the root recorded in the state find the project.
    pub(super) fn open() -> Result<Session, Failure> {
        let dir = Shared::state_dir().map_err(|e| Failure::new(1, e))?;
        let cwd = std::env::current_dir().ok();
        let root = std::env::var_os("REXOMP_ROOT_PATH")
            .map(PathBuf::from)
            .filter(|root| root.is_dir())
            .or_else(|| cwd.as_deref().and_then(Project::root))
            .or_else(|| {
                let state = Overlay::read(&dir, &Kit).ok()?.state;
                state.project.map(|project| PathBuf::from(project.root))
            })
            .ok_or_else(|| {
                Failure::new(1, "cannot find the project: run this inside its repository")
            })?;
        let project = Project::at(&root);
        let sources = Sources::from_process(Some(rexomp_config::Project {
            root: root.clone(),
            name: project.name.clone(),
        }))
        .ok_or_else(|| Failure::new(1, "no home directory"))?;
        let config = Loader::default()
            .load(&sources, Duration::from_millis(500))
            .config;
        let timeouts = config.timeouts();
        let (plugins, plugin_services) = ClientPlugins::open(
            &Where {
                dir: &dir,
                root: &root,
                project: &project.name,
                config_dir: &sources.config_home.join("rexomp"),
                config: &config,
            },
            Arc::new(SystemClock),
        );
        Ok(Session {
            plugins,
            plugin_services,
            git: GitCli::new(GitDeadlines {
                local: timeouts.git,
                worktree: timeouts.git_worktree,
                fetch_interactive: timeouts.fetch_interactive,
                fetch_background: timeouts.fetch_background,
            }),
            gh: GhCli::new(timeouts.gh),
            rex: RexCli::new(timeouts.rex),
            home: sources.home.clone(),
            config_home: sources.config_home.clone(),
            project: project.name,
            config,
            root,
            dir,
        })
    }

    pub(super) fn ctx(&self) -> Result<Ctx<'_>, Failure> {
        let var = |key: &str| std::env::var(key).ok().filter(|value| !value.is_empty());
        let bin =
            CoreProcess::binary().map_err(|e| Failure::new(1, format!("this executable: {e}")))?;
        let forward = [
            "PATH",
            "HOME",
            "XDG_STATE_HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "REXOMP_TEST_AGENT_CMD",
        ]
        .into_iter()
        .filter_map(|key| var(key).map(|value| (key.to_owned(), value)))
        .collect();
        Ok(Ctx {
            dir: &self.dir,
            root: self.root.clone(),
            project: self.project.clone(),
            git: &self.git,
            gh: &self.gh,
            rex: &self.rex,
            kit: &Kit,
            clock: &SystemClock,
            client: Shared::client(),
            env: Env {
                rex_block: var("REX_BLOCK"),
                role: rexomp_domain::naming::role_from_env(var("REXOMP_ROLE")),
                slug: var("REXOMP_SLUG"),
                ask: var("REXOMP_ASK"),
                bin,
                forward,
                config_dir: self.config_home.join("rexomp"),
            },
            subagent_pane_percent: rexomp_config::get(
                self.config.tree(),
                &["ui", "subagent_pane_percent"],
            )
            .and_then(|node| match node.value {
                Value::Integer(percent) => u8::try_from(percent).ok(),
                _ => None,
            })
            .unwrap_or(Layout::DEFAULT_AGENT_COLUMN_PERCENT),
            subagent_layout: rexomp_config::get(self.config.tree(), &["ui", "subagent_layout"])
                .and_then(|node| match &node.value {
                    Value::String(name) => SubagentLayout::from_name(name),
                    _ => None,
                })
                .unwrap_or_default(),
            plugins: &self.plugins,
            pause: std::thread::sleep,
        })
    }
}

/// `rexomp` with no arguments.
pub fn launch() -> ExitCode {
    let result = Session::open().and_then(|session| {
        let ctx = session.ctx()?;
        MasterCli::launch(&session, &ctx, false, None, &mut Terminal)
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
    let session = match Session::open() {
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
            issue,
            base,
            parent,
            yes,
        } => {
            let placement = session
                .config
                .placement(&session.root, session.home.as_deref());
            let place = |slug: &str, branch: &str| {
                placement.path(&session.root, &session.project, slug, branch)
            };
            let template = session.config.branch_template();
            let policy = format!("{:?}", session.config.location()).to_lowercase();
            let args = SpawnArgs {
                slug: &slug,
                brief: &brief,
                branch: branch.as_deref(),
                kind: kind.as_deref(),
                title: title.as_deref(),
                model: model.as_deref(),
                issue: issue.as_deref(),
                branch_template: &template,
                location_policy: &policy,
                placement: &place,
                base: base.as_deref(),
                parent,
                yes,
            };
            SpawnCommand::run(&ctx, &args, console).map(|()| ExitCode::SUCCESS)
        }
        LifecycleCommand::Wrap { result, slug } => {
            let args = WrapArgs {
                result,
                slug: slug.as_deref(),
            };
            WrapCommand::run(&ctx, &args, console).map(|outcome| ExitCode::from(outcome.code()))
        }
        LifecycleCommand::Respawn { slugs, model } => {
            RespawnCommand::run(&ctx, &slugs, model.as_deref(), console).map(|all| {
                if all {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                }
            })
        }
        LifecycleCommand::Ls => ls(&ctx, console),
        LifecycleCommand::Report { text } => {
            MessageCommand::report(&ctx, &text.join(" "), console).map(|()| ExitCode::SUCCESS)
        }
        LifecycleCommand::Tell { child, text } => {
            MessageCommand::tell(&ctx, &child, &text.join(" "), console).map(|()| ExitCode::SUCCESS)
        }
        LifecycleCommand::Review { target } => {
            super::review::open(&ctx, &session.config, target, console)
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
            respawn,
        } => run_rexomp_tab(&session, &ctx, &role, &slug, model.as_deref(), respawn),
        LifecycleCommand::InitRun { slug } => init_run(&ctx, &slug),
        LifecycleCommand::Master { model } => {
            MasterCli::master(&session, &ctx, false, model.as_deref())
        }
        LifecycleCommand::Resume { model } => {
            MasterCli::launch(&session, &ctx, true, model.as_deref(), console)
        }
        LifecycleCommand::Ask { model, text } => {
            MasterCli::ask(&session, &ctx, model.as_deref(), text, console)
        }
        LifecycleCommand::Setup {
            command: Some(SetupCommand::Detect { json }),
            ..
        } => MasterCli::detect(&session, &ctx, json),
        LifecycleCommand::Setup {
            command: None,
            model,
            stdin,
            text,
        } => MasterCli::setup(&ctx, model.as_deref(), text, stdin, console),
        LifecycleCommand::Dashboard { command } => {
            super::dashboard::run(&session, &ctx, command, console)
        }
        LifecycleCommand::Onboard {
            new,
            dismiss,
            pane,
            step,
        } => super::onboard::OnboardCli::run(&session, &ctx, new, dismiss, pane, step, console),
        LifecycleCommand::RunAgent { role, file, model } => {
            MasterCli::run_agent(&session, &ctx, &role, &file, model.as_deref())
        }
        LifecycleCommand::Ext { method, params } => MasterCli::ext(&ctx, &method, &params),
        LifecycleCommand::PrRefresh => pr_refresh(&ctx),
        LifecycleCommand::ReviewLoad { target } => {
            super::review::load(&session.git, &session.gh, &ctx, &target, console)
        }
        LifecycleCommand::ReviewSubmit { target } => {
            super::review::submit(&session.gh, &ctx, &target, console)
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
        let _ = Shared::nudge_core(&session.dir, true);
    }
    code
}

/// Cached PRs, refreshed in the background when older than a minute so `ls` never waits on gh.
fn ls(ctx: &Ctx<'_>, console: &mut dyn Console) -> Result<ExitCode, Failure> {
    let (prs, age) = PrCache::read(ctx.dir);
    if age.is_none_or(|age| age > PrCache::MAX_AGE_MS) {
        ctx.dir.create()?;
        let log = ctx.dir.logs().join("pr-refresh.log");
        let state = ctx.dir.path().as_os_str();
        let _ = Detached::spawn(
            &ctx.env.bin,
            ["_pr-refresh"],
            &[("REXOMP_STATE", state)],
            &ctx.root,
            &log,
        );
    }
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
    for rexomp_tab in state.rexomp_tabs.iter().filter(|w| {
        w.status != RexompTabStatus::Wrapped || w.wrapped_at.is_some_and(|at| at >= since)
    }) {
        if let Ok(pr) = ctx.gh.pr_for_branch(&ctx.root, &rexomp_tab.branch) {
            match pr {
                Some(pr) => prs.insert(
                    rexomp_tab.branch.clone(),
                    format!("#{} {:?}", pr.number, pr.state).to_uppercase(),
                ),
                None => prs.remove(&rexomp_tab.branch),
            };
        }
    }
    PrCache::write(ctx.dir, &prs)?;
    Ok(ExitCode::SUCCESS)
}

/// The rexompTab pane's process: renders the prompt and becomes omp (or the test hook).
fn run_rexomp_tab(
    session: &Session,
    ctx: &Ctx<'_>,
    role: &str,
    slug: &str,
    model: Option<&str>,
    respawn: bool,
) -> Result<ExitCode, Failure> {
    if role != "rexomp_tab" {
        return Err(Failure::new(1, format!("unknown role {role}")));
    }
    let state = ctx.state()?;
    let rexomp_tab = ctx.rexomp_tab(&state, slug)?;
    let mut omp = Launch::omp(session, ctx, Role::RexompTab, slug, model, "")?;
    let bin = ctx
        .env
        .bin
        .file_name()
        .map_or_else(|| "rexomp".into(), |n| n.to_string_lossy().into_owned());
    let brief_path = TabFiles::brief(&rexomp_tab);
    let get = format!("`{bin} memory get {brief_path}`");
    let brief = match state.memory.get(&brief_path) {
        Some(text) => format!("Your brief (re-read it any time with {get}):\n\n{text}"),
        None => format!(
            "Read your brief with {get} first, then start. If it finds nothing, ask the user for your brief."
        ),
    };
    let resume = rexomp_tab
        .omp_session_file
        .as_deref()
        .filter(|file| respawn && Path::new(file).is_file());
    let silent = !matches!(
        rexomp_config::get(session.config.tree(), &["rexomp_tab", "respawn_note"]).map(|n| &n.value),
        Some(rexomp_config::Value::String(note)) if note == "message"
    );
    let (args, quiet_note) = RexompTabStart::args(&brief, resume, respawn, silent);
    omp.extend(args);
    let work_band = !matches!(
        rexomp_config::get(session.config.tree(), &["ui", "work_band"]).map(|n| &n.value),
        Some(rexomp_config::Value::Boolean(false))
    );
    if let (true, Some(block)) = (work_band, ctx.env.rex_block.as_deref()) {
        Launch::band(ctx, block, &["--view", "rexomp_tab", "--slug", slug]);
    }
    // A tab delivers its own inbox (§7.7) like a master: same `inbox.on_open`.
    let on_open =
        match rexomp_config::get(session.config.tree(), &["inbox", "on_open"]).map(|n| &n.value) {
            Some(rexomp_config::Value::String(mode)) => mode.clone(),
            _ => "hold".to_owned(),
        };
    let mut vars = vec![
        ("REXOMP_SLUG", slug.to_owned()),
        ("REXOMP_WORKTREE_PATH", rexomp_tab.worktree.clone()),
        ("REXOMP_INBOX_ON_OPEN", on_open),
    ];
    if let Some(parent) = &rexomp_tab.parent {
        vars.push(("REXOMP_PARENT", parent.clone()));
    }
    if let Some(note) = quiet_note {
        vars.push(("REXOMP_RESPAWN_NOTE", note));
    }
    Err(Launch::exec(
        ctx,
        omp,
        Path::new(&rexomp_tab.worktree),
        Role::RexompTab,
        &vars,
    ))
}

/// How a rexompTab's omp starts: a spawn sends the brief (that is the task); a respawn resumes its
/// session without a first message, the note joining its context silently
/// (`rexomp_tab.respawn_note = "message"` sends it instead, which starts a turn).
struct RexompTabStart;

impl RexompTabStart {
    const NOTE: &str = "rexomp: your tab was reopened (respawn). Continue where you left off; check git status first.";

    /// omp's trailing arguments, and the note for the extension to add as silent context.
    fn args(
        brief: &str,
        resume: Option<&str>,
        respawn: bool,
        silent: bool,
    ) -> (Vec<String>, Option<String>) {
        match (respawn, resume) {
            (true, Some(file)) if silent => (
                vec!["--resume".to_owned(), file.to_owned()],
                Some(Self::NOTE.to_owned()),
            ),
            (true, Some(file)) => (
                vec![
                    "--resume".to_owned(),
                    file.to_owned(),
                    "--".to_owned(),
                    Self::NOTE.to_owned(),
                ],
                None,
            ),
            // No session to resume: the agent starts over from its brief.
            (true, None) => (
                vec!["--".to_owned(), format!("{brief}\n\n{}", Self::NOTE)],
                None,
            ),
            (false, _) => (vec!["--".to_owned(), brief.to_owned()], None),
        }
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
    InitRunner::run(
        &files,
        Path::new(&rexomp_tab.worktree),
        &env,
        &super::panes::PtyPort,
    )
    .map_err(|e| Failure::new(1, format!("init runner: {e}")))?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::RexompTabStart;

    #[test]
    fn a_respawn_resumes_without_a_first_message_unless_configured() {
        let (args, note) = RexompTabStart::args("brief", Some("/s.jsonl"), true, true);
        assert_eq!(args, ["--resume", "/s.jsonl"]);
        assert_eq!(note.as_deref(), Some(RexompTabStart::NOTE));
        let (args, note) = RexompTabStart::args("brief", Some("/s.jsonl"), true, false);
        assert_eq!(args, ["--resume", "/s.jsonl", "--", RexompTabStart::NOTE]);
        assert_eq!(note, None);
    }

    #[test]
    fn a_spawn_sends_the_brief_and_a_respawn_without_a_session_starts_over_from_it() {
        assert_eq!(
            RexompTabStart::args("brief", None, false, true),
            (vec!["--".to_owned(), "brief".to_owned()], None)
        );
        let (args, note) = RexompTabStart::args("brief", None, true, true);
        assert_eq!(args[0], "--");
        assert!(args[1].starts_with("brief\n\nrexomp: your tab was reopened"));
        assert_eq!(note, None);
    }
}
