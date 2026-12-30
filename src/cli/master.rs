//! `rexomp` (no arguments), `master`, `ask` and the agent launchers (§5.4, §10.1, §14):
//! every agent runs omp with the launch package (`-e`), its rendered role prompt and its model role.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rexomp_agent::agent::AgentCommand;
use rexomp_agent::native::{NATIVES_ENV, NativeAgent, Natives};
use rexomp_agent::prompt::{Prompt, PromptVars, Role};
use rexomp_agent::subagents::{
    Access, CALLER_ENV, Entry, NATIVE_REFUSAL_ENV, NATIVE_TEMPLATE, NO_NESTING, Rule, SUB_ENV,
    SubVars, Subagents,
};
use rexomp_agent::{Agent, AgentKind, ModelArgs, Start};
use rexomp_client::agent::{AgentChoice, ModelFlags, StartSettings};
use rexomp_client::layout::LayoutExec;
use rexomp_client::lifecycle::agent_pane::AgentPane;
use rexomp_client::lifecycle::agent_tab::AgentTab;
use rexomp_client::lifecycle::claim::Claim;
use rexomp_client::lifecycle::master::MasterCommand;
use rexomp_client::lifecycle::{Console, Ctx, Failure, TabFiles};
use rexomp_client::setup::{Detect, DetectInput, Detected};
use rexomp_config::scripts::ProjectScripts;
use rexomp_config::{SetupProgress, SubagentDef, SubagentUse};
use rexomp_domain::memory::MemoryKit;
use rexomp_domain::ops::Op;
use rexomp_domain::ports::{PortError, Rex};
use rexomp_domain::state::{AgentDefaults, Master, RexompTabStatus, State};
use rexomp_exec::atomic::Atomic;
use rexomp_exec::{Attached, Process, System};
use rexomp_memory::Kit;
use rexomp_proto::rpc::{AgentReport, MasterRegister, method};
use rexomp_rex::RexCli;
use rexomp_store::triggers::TriggerRecord;

use super::attachments::Attachments;
use super::lifecycle::MasterArgs;
use super::sandbox::SubRights;
use super::shared::Shared;
use super::side_agent::SideAgentCli;
use super::update::UpdateCli;
use rexomp_core::session::Session;

/// The index part of the master's prompt is capped like the extension's re-injection (§6.3).
const INDEX_MAX: usize = 2048;

/// A subagent to start, or to resume.
pub(super) struct SubLaunch<'a> {
    pub(super) id: &'a str,
    pub(super) name: &'a str,
    pub(super) agent: AgentKind,
    pub(super) model: Option<&'a str>,
    pub(super) effort: Option<&'a str>,
    /// `subagents.<name>.prompt`; empty for none.
    pub(super) instructions: &'a str,
    pub(super) rights: &'a SubRights,
}

/// An agent to run: its command line, and what its hooks and its inbox go by.
pub(super) struct Launched {
    pub(super) argv: Vec<String>,
    pub(super) vars: Vec<(&'static str, String)>,
}

pub(super) struct Launch;

impl Launch {
    /// Opens the Work pane band above a rexompTab's columns (§13.3). Detached, so the agent
    /// never waits on Rex or the layout lock.
    pub(super) fn band(ctx: &Ctx<'_>, block: &str, args: &[&str]) {
        let key = format!("band-{block}");
        let args: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        let argv = [
            "pane",
            "open",
            "--kind",
            "band",
            "--label",
            "Rexomp: Work",
            "--key",
            &key,
            "--",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .chain(Self::dashboard_argv(ctx, block, &args))
        .collect();
        Self::detach(ctx, block, argv);
    }

    pub(super) fn dashboard(ctx: &Ctx<'_>, block: &str) {
        Self::detach(
            ctx,
            block,
            vec!["dashboard".to_owned(), "_panes".to_owned()],
        );
    }

    pub(super) fn dashboard_argv(ctx: &Ctx<'_>, block: &str, args: &[String]) -> Vec<String> {
        std::iter::once("env".to_owned())
            .chain(ctx.env.forward.iter().map(|(k, v)| format!("{k}={v}")))
            .chain([
                format!("REXOMP_STATE={}", ctx.dir.path().display()),
                format!("REXOMP_ROOT_PATH={}", ctx.root.display()),
                format!("REXOMP_ANCHOR_BLOCK={block}"),
                ctx.env.bin.display().to_string(),
                "dashboard".to_owned(),
                "run".to_owned(),
            ])
            .chain(args.iter().cloned())
            .collect()
    }

    fn detach(ctx: &Ctx<'_>, block: &str, argv: Vec<String>) {
        let log = ctx.dir.logs().join("band.log");
        let _ = ctx.dir.create();
        let _ = rexomp_exec::Detached::spawn(
            &ctx.env.bin,
            argv,
            &[("REX_BLOCK", std::ffi::OsStr::new(block))],
            &ctx.root,
            &log,
        );
    }

    /// The agent's launch package under `$XDG_DATA_HOME` (omp: `rexomp/omp/<version>-<hash>/`),
    /// beside the `rexomp` install.
    pub(super) fn package(session: &Session, agent: &dyn Agent) -> Result<PathBuf, Failure> {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| session.home.as_ref().map(|home| home.join(".local/share")))
            .ok_or_else(|| Failure::new(1, "no home directory"))?;
        agent.package(&data).map_err(|e| {
            Failure::new(
                1,
                format!("writing the {} launch package: {e}", agent.kind().name()),
            )
        })
    }

    /// The command agents run, by name: its directory is first on their PATH.
    fn bin(ctx: &Ctx<'_>) -> String {
        ctx.env
            .bin
            .file_name()
            .map_or_else(|| "rexomp".into(), |n| n.to_string_lossy().into_owned())
    }

    /// The subagents a `role` agent sees, `child` being a rexompTab another one spawned and
    /// `natives` those its own tool runs; `None` when it sees none, and for a subagent.
    fn subagents<'a>(
        config: &'a rexomp_config::Subagents,
        role: Role,
        child: bool,
        natives: &[NativeAgent],
    ) -> Option<Subagents<'a>> {
        let settings = role.settings(child);
        let rule = match config.usage_for(settings) {
            SubagentUse::Prefer => Rule::Prefer,
            SubagentUse::Only => Rule::Only,
            SubagentUse::Ask => Rule::Ask,
            SubagentUse::Native => Rule::Native,
            SubagentUse::Off => return None,
        };
        let entries: Vec<Entry<'_>> = config
            .visible(settings)
            .map(|(name, def)| Entry {
                name,
                description: &def.description,
                write: def.write,
                explicit: def.explicit,
                native: natives.iter().any(|native| native.name == name),
            })
            .collect();
        (role != Role::Sub && !entries.is_empty()).then_some(Subagents {
            rule,
            entries,
            // As `SubRights::of` decides it from the records.
            read_only: role != Role::RexompTab,
        })
    }

    /// The definitions that name `agent` itself and that its own subagent tool can run as they are.
    fn natives(
        session: &Session,
        ctx: &Ctx<'_>,
        agent: &dyn Agent,
        package: &Path,
        role: Role,
        child: bool,
        slug: &str,
    ) -> Result<Vec<NativeAgent>, Failure> {
        let config = session.config.subagents();
        let own: Vec<(&str, &SubagentDef)> = config
            .visible(role.settings(child))
            .filter(|(_, def)| def.agent == agent.kind().name())
            .collect();
        if own.is_empty() {
            return Ok(Vec::new());
        }
        // As `SubRights::of` decides it from the records.
        let access = match role {
            Role::RexompTab if ctx.rexomp_tab(&ctx.state()?, slug)?.in_place => Access::Checkout,
            Role::RexompTab => Access::Worktree,
            _ => Access::ReadOnly,
        };
        let cwd = Self::cwd();
        let user = session.config.user();
        let deadline = session.config.timeouts().omp_config;
        let bin = Self::bin(ctx);
        let words = agent.words(Role::Sub, package);
        let natives = own.into_iter().filter_map(|(name, def)| {
            let access = if def.write { access } else { Access::ReadOnly };
            let vars = PromptVars {
                user_name: &user.name,
                language: &user.language,
                project: &ctx.project,
                root: &ctx.root.display().to_string(),
                memory: &ctx.dir.memory().display().to_string(),
                bin: &bin,
                slug: "",
                parent: "",
                delivery: "",
                instructions: "",
                in_place: false,
                subagents: None,
                sub: Some(SubVars {
                    name,
                    access,
                    instructions: def.prompt.as_deref().unwrap_or_default(),
                }),
            };
            let flags = ModelFlags {
                model: def.model.as_deref(),
                effort: def.effort.as_deref(),
            };
            let started = StartSettings::named(agent.kind(), flags, deadline).resolve(ctx, &cwd);
            let native = NativeAgent {
                name: name.to_owned(),
                description: def.description.clone(),
                model: started.model,
                effort: started.effort,
                write: access != Access::ReadOnly,
                prompt: Prompt::render(
                    Role::Sub,
                    NATIVE_TEMPLATE,
                    &vars,
                    &words,
                    &session.config_home.join("rexomp"),
                ),
            };
            // An omp `@role` that omp does not know is no model.
            let keeps_model = def.model.is_some() == native.model.is_some();
            (keeps_model && agent.takes(&native, &cwd)).then_some(native)
        });
        Ok(natives.collect())
    }

    #[allow(clippy::too_many_arguments)]
    fn prompt(
        session: &Session,
        ctx: &Ctx<'_>,
        agent: &dyn Agent,
        package: &Path,
        role: Role,
        slug: &str,
        extra: &str,
        subagents: Option<&Subagents<'_>>,
        sub: Option<&SubLaunch<'_>>,
    ) -> Result<PathBuf, Failure> {
        let bin = Self::bin(ctx);
        let user = session.config.user();
        let wrap = session.config.wrap();
        let (parent, in_place) = match role {
            Role::RexompTab => {
                let tab = ctx.rexomp_tab(&ctx.state()?, slug)?;
                (tab.parent, tab.in_place)
            }
            Role::Master => (None, !session.config.spawn_worktree()),
            _ => (None, false),
        };
        let vars = PromptVars {
            user_name: &user.name,
            language: &user.language,
            project: &ctx.project,
            root: &ctx.root.display().to_string(),
            memory: &ctx.dir.memory().display().to_string(),
            bin: &bin,
            slug,
            parent: parent.as_deref().unwrap_or_default(),
            delivery: &wrap.delivery,
            instructions: &wrap.instructions,
            in_place,
            subagents,
            sub: sub.map(|sub| SubVars {
                name: sub.name,
                access: if sub.rights.is_read_only() {
                    Access::ReadOnly
                } else if sub.rights.may_commit() {
                    Access::Worktree
                } else {
                    Access::Checkout
                },
                instructions: sub.instructions,
            }),
        };
        let mut words = agent.words(role, package);
        // The master's prompt names the rexompTabs' sessions, not its own.
        if role == Role::Master
            && let Ok(tabs) = Self::choose(session, Role::RexompTab, None)
        {
            words.session = tabs.kind.agent().words(Role::RexompTab, package).session;
        }
        let mut text = Prompt::render(
            role,
            agent.prompt(role),
            &vars,
            &words,
            &session.config_home.join("rexomp"),
        );
        // A persona changes the tone of chats with the user (R-X2), so only these roles get it.
        let persona = session.config.persona();
        if matches!(role, Role::Master | Role::RexompTab | Role::Ask) && !persona.is_empty() {
            match session.plugins.persona(&persona) {
                Some(persona) => {
                    text.push_str("\n\n");
                    text.push_str(&persona);
                }
                None => eprintln!(
                    "rexomp: unknown persona \"{persona}\" (none used): `rexomp plugin info personas`"
                ),
            }
        }
        text.push_str(extra);
        // Two subagents or rexompTabs may start at once, each with its own prompt.
        let file = match (sub, role) {
            (Some(sub), _) => ctx.dir.sub(sub.id).join("prompt.md"),
            (None, Role::RexompTab) => TabFiles::prompt(ctx.dir, slug),
            (None, _) => ctx
                .dir
                .path()
                .join("prompts")
                .join(format!("{}.md", role.name())),
        };
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| Failure::new(1, e.to_string()))?;
        }
        if std::fs::read(&file).is_ok_and(|old| old == text.as_bytes()) {
            return Ok(file);
        }
        Atomic::write(&ctx.dir.tmp(), &file, text.as_bytes())
            .map_err(|e| Failure::new(1, e.to_string()))?;
        Ok(file)
    }

    /// The agent `role` starts, `flag` being the user's `--agent`; refused when not installed.
    pub(super) fn choose(
        session: &Session,
        role: Role,
        flag: Option<&str>,
    ) -> Result<AgentChoice, Failure> {
        AgentChoice::resolve(&session.config, role.name(), flag)
    }

    /// `kind` as a `role` agent, with the model and effort `started`; `child`: a rexompTab another
    /// one spawned.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn start(
        session: &Session,
        ctx: &Ctx<'_>,
        kind: AgentKind,
        role: Role,
        child: bool,
        slug: &str,
        started: &ModelArgs,
        extra: &str,
        start: Start<'_>,
    ) -> Result<Launched, Failure> {
        let agent = kind.agent();
        let package = Self::package(session, agent)?;
        let config = session.config.subagents();
        let natives = Self::natives(session, ctx, agent, &package, role, child, slug)?;
        let subagents = Self::subagents(&config, role, child, &natives);
        let prompt = Self::prompt(
            session,
            ctx,
            agent,
            &package,
            role,
            slug,
            extra,
            subagents.as_ref(),
            None,
        )?;
        let natives = Self::write_natives(ctx, agent, natives)?;
        let refusal = subagents
            .as_ref()
            .and_then(|subagents| subagents.native_refusal(&Self::bin(ctx)));
        let is_caller = subagents.as_ref().is_some_and(Subagents::has_sub)
            || (subagents.is_some() && Self::has_subs(ctx)?);
        let vars = [
            is_caller.then(|| (CALLER_ENV, "1".to_owned())),
            natives.as_ref().map(|natives| (NATIVES_ENV, natives.env())),
            refusal.clone().map(|refusal| (NATIVE_REFUSAL_ENV, refusal)),
        ]
        .into_iter()
        .flatten()
        .collect();
        let argv = agent.argv(&rexomp_agent::Launch {
            role,
            package: &package,
            prompt: &prompt,
            model: started.model.as_deref(),
            effort: started.effort.as_deref(),
            unattended: matches!(
                role,
                Role::Ask | Role::Setup | Role::Dashboard | Role::Trigger
            ),
            native_subagents: refusal.is_none() || natives.is_some(),
            natives: natives.as_ref(),
            start,
        });
        Ok(Launched { argv, vars })
    }

    fn write_natives(
        ctx: &Ctx<'_>,
        agent: &dyn Agent,
        agents: Vec<NativeAgent>,
    ) -> Result<Option<Natives>, Failure> {
        if agents.is_empty() {
            return Ok(None);
        }
        let root = ctx.dir.path().join("native");
        let files = agent.native_files(&agents);
        let dir = if files.is_empty() {
            root
        } else {
            Natives::write(&root, agent.kind().name(), &files)
                .map_err(|e| Failure::new(1, format!("writing the subagents: {e}")))?
        };
        Ok(Some(Natives { agents, dir }))
    }

    /// Whether this pane's agent has subs, from before its definitions changed or its restart.
    fn has_subs(ctx: &Ctx<'_>) -> Result<bool, Failure> {
        let Some(block) = &ctx.env.rex_block else {
            return Ok(false);
        };
        Ok(ctx
            .state()?
            .subs
            .values()
            .any(|sub| sub.caller.block == *block))
    }

    /// Where this process runs, and so where its agent looks up its settings.
    pub(super) fn cwd() -> PathBuf {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }

    /// The argv of a subagent, not yet inside its sandbox. A new one's first message is its task.
    /// Without a model or an effort of its own, the harness's default applies.
    pub(super) fn sub_argv(
        session: &Session,
        ctx: &Ctx<'_>,
        sub: &SubLaunch<'_>,
        start: Start<'_>,
    ) -> Result<Vec<String>, Failure> {
        let agent = sub.agent.agent();
        let package = Self::package(session, agent)?;
        let prompt = Self::prompt(
            session,
            ctx,
            agent,
            &package,
            Role::Sub,
            "",
            "",
            None,
            Some(sub),
        )?;
        let flags = ModelFlags {
            model: sub.model,
            effort: sub.effort,
        };
        let deadline = session.config.timeouts().omp_config;
        let started = StartSettings::named(sub.agent, flags, deadline).resolve(ctx, &Self::cwd());
        Ok(agent.argv(&rexomp_agent::Launch {
            role: Role::Sub,
            package: &package,
            prompt: &prompt,
            model: started.model.as_deref(),
            effort: started.effort.as_deref(),
            // One that may write asks what its caller's harness would ask: the sandbox does not
            // hold what leaves by the network.
            unattended: sub.rights.is_read_only(),
            native_subagents: false,
            natives: None,
            start,
        }))
    }

    /// The environment of the subagent `id`: what its hooks and its inbox go by.
    pub(super) fn sub_vars(id: &str) -> Vec<(&'static str, String)> {
        vec![
            (SUB_ENV, id.to_owned()),
            (NATIVE_REFUSAL_ENV, NO_NESTING.to_owned()),
            // A follow-up may be what reopened it: nobody else starts its turn.
            ("REXOMP_INBOX_ON_OPEN", "deliver".to_owned()),
        ]
    }

    /// Runs the agent (omp, or the test hook) with the role's environment until it ends, and
    /// returns its exit code. This process stays: Rex restores a pane from the program it started,
    /// and an agent restored alone would lack its environment. `started` gets the agent's pid.
    pub(super) fn run(
        ctx: &Ctx<'_>,
        agent: Vec<String>,
        cwd: &Path,
        role: Role,
        vars: &[(&str, String)],
        started: impl FnOnce(u32),
    ) -> Result<ExitCode, Failure> {
        let (program, mut command) = Self::command(ctx, agent, cwd, role, vars);
        let code = Attached::run(&mut command, started)
            .map_err(|error| Failure::new(1, format!("cannot run {program}: {error}")))?;
        Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)))
    }

    fn command(
        ctx: &Ctx<'_>,
        agent: Vec<String>,
        cwd: &Path,
        role: Role,
        vars: &[(&str, String)],
    ) -> (String, std::process::Command) {
        let argv = AgentCommand::from_env(agent);
        let bin = ctx.env.bin.display().to_string();
        let path = match (ctx.env.bin.parent(), std::env::var("PATH")) {
            (Some(dir), Ok(path)) => format!("{}:{path}", dir.display()),
            (_, Ok(path)) => path,
            _ => String::new(),
        };
        let mut command = std::process::Command::new(&argv[0]);
        command
            .args(&argv[1..])
            .current_dir(cwd)
            .env("PATH", path)
            .env("REXOMP_ROLE", role.name())
            .env("REXOMP_STATE", ctx.dir.path())
            .env("REXOMP_PROJECT", &ctx.project)
            .env("REXOMP_ROOT_PATH", &ctx.root)
            .env("REXOMP_BIN", &bin)
            .env("REXOMP_SOCKET", ctx.dir.socket())
            .env("REXOMP_CONFIG_DIR", &ctx.env.config_dir);
        for (key, value) in vars {
            command.env(key, value);
        }
        (argv[0].clone(), command)
    }
}

/// How the user opens a master.
#[derive(Clone, Copy)]
pub(super) enum Opening<'a> {
    Fresh {
        agent: Option<&'a str>,
        flags: ModelFlags<'a>,
        /// Those of the master a restart replaces.
        defaults: Option<&'a AgentDefaults>,
    },
    Resume {
        flags: ModelFlags<'a>,
    },
    /// The master this pane had when Rex stopped, on its own conversation.
    Restore,
}

impl<'a> Opening<'a> {
    pub(super) fn fresh(args: &'a MasterArgs, defaults: Option<&'a AgentDefaults>) -> Opening<'a> {
        Opening::Fresh {
            agent: args.agent.as_deref(),
            flags: ModelFlags {
                model: args.model.as_deref(),
                effort: args.effort.as_deref(),
            },
            defaults,
        }
    }
}

/// The master to start: the session it resumes, if any, and what its agent starts with.
struct Opened {
    session_file: Option<String>,
    start: StartSettings,
    /// `--agent` for a new master in another pane; none when nobody named one, or on a resume.
    agent_args: Vec<String>,
    /// Started before: with the defaults recorded then, if any were.
    recorded: Option<Option<AgentDefaults>>,
}

pub(super) struct MasterCli;

impl MasterCli {
    /// `rexomp` without a command starts a fresh master, `rexomp resume` resumes the latest one
    /// (§5.4).
    pub(super) fn launch(
        session: &Session,
        ctx: &Ctx<'_>,
        opening: Opening<'_>,
        console: &mut dyn Console,
    ) -> Result<ExitCode, Failure> {
        if let Some(block) = &ctx.env.rex_block {
            if let Opening::Resume { flags } = opening {
                let state = ctx.state()?;
                // A master in the pane of a side agent started there since.
                if MasterCommand::restored(&state, block).is_none()
                    && state.side_agent_in(block).is_some()
                {
                    return SideAgentCli::reopen(session, ctx, block, flags);
                }
            }
            return Self::master(session, ctx, opening);
        }
        let opened = Self::open(session, &ctx.state()?, opening, "")?;
        let (command, agent, flags) = match opening {
            Opening::Fresh { flags, .. } => ("master", opened.agent_args, flags),
            Opening::Resume { flags } => ("resume", Vec::new(), flags),
            Opening::Restore => return Err(Failure::new(1, "restore runs in a Rex pane")),
        };
        let args = std::iter::once(command.to_owned())
            .chain(agent)
            .chain(flags.args().map(str::to_owned))
            .collect();
        let rex = RexCli::new(session.config.timeouts().rex);
        Self::open_session(&rex, ctx, args, console)
    }

    /// Outside Rex: a new session for the project whose pane runs `rexomp <args>`, then shown
    /// in the app.
    fn open_session(
        rex: &RexCli,
        ctx: &Ctx<'_>,
        args: Vec<String>,
        console: &mut dyn Console,
    ) -> Result<ExitCode, Failure> {
        let mut argv = vec!["env".to_owned()];
        argv.extend(
            ctx.env
                .forward
                .iter()
                .map(|(key, value)| format!("{key}={value}")),
        );
        argv.push(format!("REXOMP_STATE={}", ctx.dir.path().display()));
        argv.push(ctx.env.bin.display().to_string());
        argv.extend(args);
        let (session, window) = rex.session_new(&ctx.project, &ctx.root, &argv)?;
        let apps = rex.apps()?;
        match apps.first() {
            Some(app) => match rex.select(&app.client_id, &session, &window) {
                Ok(()) => console.out(&format!(
                    "rexomp: opened {} in a new Rex session",
                    ctx.project
                )),
                Err(error @ PortError::RemoteControlOff) => console.out(&format!(
                    "rexomp: {error}; {} runs in Rex session {session}, tab {window}",
                    ctx.project
                )),
                Err(error) => return Err(error.into()),
            },
            None => console.out(&format!(
                "rexomp: started {} in Rex session {session}; no Rex app is connected",
                ctx.project
            )),
        }
        Ok(ExitCode::SUCCESS)
    }

    /// Turns this pane into a master: silent start, fresh or on the latest master session (§10.1).
    pub(super) fn master(
        session: &Session,
        ctx: &Ctx<'_>,
        opening: Opening<'_>,
    ) -> Result<ExitCode, Failure> {
        let block = ctx
            .env
            .rex_block
            .clone()
            .ok_or_else(|| Failure::new(1, "run the master inside a Rex pane"))?;
        let (claim, state) = match opening {
            Opening::Restore => {
                Claim::once_ended(ctx, |state| MasterCommand::agents_of(state, &block))?
            }
            // The one this pane had may still be ending, or be suspended.
            Opening::Resume { .. } => Claim::once_ended(ctx, |state| {
                MasterCommand::agent_in(state, &block).into_iter().collect()
            })?,
            Opening::Fresh { .. } => (Claim::take(ctx)?, ctx.state()?),
        };
        let Opened {
            session_file,
            start: settings,
            recorded,
            ..
        } = Self::open(session, &state, opening, &block)?;
        let register = |defaults| {
            MasterCommand::register(ctx, &block, session_file.clone(), &settings, defaults)
        };
        // Nobody else can resume a new conversation: only a recorded one needs the claim.
        let reopened = recorded.map(register).transpose()?;
        drop(claim);
        let started = settings.resolve(ctx, &Launch::cwd());
        let master = match reopened {
            Some(master) => master,
            None => register(Some(settings.defaults_of(&started)))?,
        };
        // A master that ended closes its panes: those still here ended with Rex. A plain shell may
        // have opened others, which still run.
        let is_restored = matches!(opening, Opening::Restore);
        LayoutExec::close_left(ctx, &block, |pane| {
            is_restored || ctx.is_left_shell(&pane.block)
        })?;
        // They last as long as the master's session, which a restart of Rex does not end.
        if !is_restored {
            match super::trigger::TriggerCli::files(session).clear_temp() {
                Ok(ids) => ids
                    .iter()
                    .filter_map(|id| TriggerRecord::remove(ctx.dir, id).err())
                    .for_each(|error| eprintln!("rexomp: warning: {error}")),
                Err(error) => {
                    eprintln!("rexomp: warning: temporary triggers not cleared: {error}")
                }
            }
        }
        let _ = super::shared::Shared::nudge_core(ctx.dir);
        Self::rename(session, ctx, &master, &block);
        Launch::dashboard(ctx, &block);
        let start = match session_file.as_deref() {
            Some(session_file) => Start::Resume {
                session_file,
                message: None,
            },
            None => Start::New { message: None },
        };
        let Launched { argv, mut vars } = Launch::start(
            session,
            ctx,
            settings.kind,
            Role::Master,
            false,
            "",
            &started,
            &Self::memory_context(&state),
            start,
        )?;
        let on_open = session.config.inbox_on_open();
        rexomp_config::migrate::write_all(&session.config_home)
            .into_iter()
            .chain(rexomp_tui::migrate::write_all(
                &session.config_home.join("rexomp").join("dashboard"),
            ))
            .for_each(|failure| eprintln!("rexomp: warning: {failure}"));
        let seen = SetupProgress::load(&session.config_home).seen;
        let upgrading = super::dashboard::get_upgrade_request(session).and_then(|request| {
            let version = env!("CARGO_PKG_VERSION");
            let label = match seen.as_deref() {
                Some(from) if from != version => {
                    format!("Dashboard agent: ⬆️ rexomp {from} → {version} · dashboard update")
                }
                _ => format!("Dashboard agent: ⬆️ rexomp {version} · dashboard update"),
            };
            Self::agent_tab(
                session,
                ctx,
                Role::Dashboard,
                &label,
                false,
                &request.text,
                None,
                None,
                &[("REXOMP_CLOSE_ON_APPLY", "1".to_owned())],
            )
            .map_err(|failure| eprintln!("rexomp: warning: {}", failure.message))
            .ok()
            .map(|()| request)
        });
        // Display-only lines for the master (§20.3): a receipt warning, what's new.
        let notices = UpdateCli::notices(&session.config, &session.config_home)
            .into_iter()
            .chain(upgrading.map(|request| {
                let items = [
                    (request.templates, "template(s)"),
                    (request.panels, "built-in panel(s)"),
                ]
                .into_iter()
                .filter(|(names, _)| !names.is_empty())
                .map(|(names, kind)| format!("the {} {kind}", names.join(", ")))
                .collect::<Vec<_>>()
                .join(" and ");
                format!(
                    "Dashboard update: rexomp is upgrading {items} in its own tab, automatically; nothing to do. `rexomp dashboard undo` restores the previous version."
                )
            }))
            .collect::<Vec<_>>()
            .join("\n");
        if seen.is_none() {
            let _ = super::onboard::save_seen(session)
                .map_err(|error| eprintln!("rexomp: warning: {error}"));
        }
        vars.extend([
            ("REXOMP_INBOX_ON_OPEN", on_open),
            ("REXOMP_NOTICES", notices),
        ]);
        let code = Launch::run(ctx, argv, &ctx.root, Role::Master, &vars, |pid| {
            let _ = MasterCommand::record_agent(ctx, &master, pid);
        })?;
        // Not when Rex stops: what is beside it comes back too.
        if code != ExitCode::from(Attached::HUNG_UP)
            && let Ok(state) = ctx.state()
        {
            for pane in state.panes.iter().filter(|pane| pane.anchor == block) {
                let _ = ctx.rex.block_close(&pane.block);
            }
        }
        println!("rexomp: run `rexomp resume` to resume this session");
        Ok(code)
    }

    /// A resumed session keeps the agent, model and effort it was started with, unless a flag
    /// names another one.
    fn open(
        session: &Session,
        state: &State,
        opening: Opening<'_>,
        block: &str,
    ) -> Result<Opened, Failure> {
        let role = Role::Master.settings(false);
        let (resumed, agent, flags, defaults) = match opening {
            Opening::Fresh {
                agent,
                flags,
                defaults,
            } => (None, agent, flags, defaults),
            Opening::Resume { flags } => {
                (MasterCommand::resume_from(state, block), None, flags, None)
            }
            Opening::Restore => {
                let master = MasterCommand::restored(state, block)
                    .ok_or_else(|| Failure::new(1, "no master ran in this pane"))?;
                (Some(master), None, ModelFlags::default(), None)
            }
        };
        let Some(master) = resumed else {
            let choice = Launch::choose(session, Role::Master, agent)?;
            flags.check(choice.kind, choice.named_by())?;
            return Ok(Opened {
                session_file: None,
                start: StartSettings::recorded(&session.config, choice.kind, role, flags, defaults),
                agent_args: choice.args(),
                recorded: defaults.map(|defaults| Some(defaults.clone())),
            });
        };
        let kind = AgentKind::recorded(master.agent.as_deref()).map_err(|error| {
            Failure::new(
                1,
                format!(
                    "{error}, so the last master cannot be resumed; start a new one with `rexomp`"
                ),
            )
        })?;
        flags.check(kind, None)?;
        Ok(Opened {
            session_file: MasterCommand::session(master).map(str::to_owned),
            start: StartSettings::recorded(
                &session.config,
                kind,
                role,
                flags.or(master.model.as_deref(), master.effort.as_deref()),
                master.defaults.as_ref(),
            ),
            agent_args: Vec::new(),
            recorded: Some(master.defaults.clone()),
        })
    }

    /// The session, tab and pane labels, on a thread: omp starts without waiting on Rex (§5.2).
    fn rename(session: &Session, ctx: &Ctx<'_>, master: &Master, block: &str) {
        let rex = RexCli::new(session.config.timeouts().rex);
        let labels = (
            master.rex_session.clone(),
            format!("{} - rexomp", ctx.project),
            format!("Master: {}", ctx.project),
            master.window.clone(),
            block.to_owned(),
        );
        std::thread::spawn(move || {
            let (rex_session, session_label, master_label, window, block) = labels;
            let _ = rex.session_rename(&rex_session, &session_label);
            let _ = rex.window_rename(&rex_session, &window, &master_label);
            let _ = rex.block_rename(&block, &master_label);
        });
    }

    /// The memory index and the work in flight, appended to the master's prompt (§6.3).
    fn memory_context(state: &State) -> String {
        let mut index = Kit.index(state);
        if index.len() > INDEX_MAX {
            let cut = index[..INDEX_MAX].rfind('\n').unwrap_or(INDEX_MAX);
            index.truncate(cut);
            index.push_str("\n… (index truncated; read README.md in the memory dir)");
        }
        let rexomp_tabs: Vec<_> = state
            .rexomp_tabs
            .iter()
            .filter(|w| w.status != RexompTabStatus::Wrapped)
            .cloned()
            .collect();
        format!(
            "\n## Memory index\n\n{index}\n\n## In flight\n\n{}",
            Kit.in_flight(&rexomp_tabs)
        )
    }

    /// `rexomp ask`: an agent in its own tab that answers on the main checkout.
    pub(super) fn ask(
        session: &Session,
        ctx: &Ctx<'_>,
        model: Option<&str>,
        agent: Option<&str>,
        text: Vec<String>,
        console: &mut dyn Console,
    ) -> Result<ExitCode, Failure> {
        if ctx.env.role.as_deref() != Some("master") {
            return Err(Failure::new(1, "ask is for the rexomp master"));
        }
        if !session.config.ask_enabled() {
            return Err(Failure::new(
                1,
                "ask is disabled: rexomp config set ask.enabled true",
            ));
        }
        let text = if text.is_empty() {
            Self::stdin()?
        } else {
            text.join(" ")
        };
        if text.trim().is_empty() {
            return Err(Failure::new(
                1,
                "usage: rexomp ask [--agent <agent>] [--model <model>] -- <text>   (or the text on stdin)",
            ));
        }
        let text = Attachments::hand_over(ctx.dir, text)?;
        let label = Self::label("Ask", &text);
        Self::agent_tab(
            session,
            ctx,
            Role::Ask,
            &label,
            true,
            &text,
            model,
            agent,
            &[],
        )?;
        console.out(&format!("ask opened in a new tab: {label}"));
        Ok(ExitCode::SUCCESS)
    }

    /// `rexomp setup`: the setup agent in a pane beside this one; without a request it
    /// inspects and proposes.
    pub(super) fn setup(
        session: &Session,
        ctx: &Ctx<'_>,
        model: Option<&str>,
        text: Vec<String>,
        stdin: bool,
        console: &mut dyn Console,
    ) -> Result<ExitCode, Failure> {
        let text = if stdin {
            Self::stdin()?
        } else {
            text.join(" ")
        };
        let text = Attachments::hand_over(ctx.dir, text)?;
        let label = if text.trim().is_empty() {
            "Config".to_owned()
        } else {
            Self::label("Config", &text)
        };
        let block = ctx
            .env
            .rex_block
            .as_deref()
            .ok_or_else(|| Failure::new(1, "setup runs in a Rex pane"))?;
        Self::setup_pane(session, ctx, block, &label, &text, model)?;
        console.out(&format!("setup opened beside this pane: {label}"));
        Ok(ExitCode::SUCCESS)
    }

    /// `rexomp dashboard edit`: the dashboard agent in its own tab (§18.6); without a request it
    /// proposes ideas.
    pub(super) fn dashboard(
        session: &Session,
        ctx: &Ctx<'_>,
        model: Option<&str>,
        text: &str,
        console: &mut dyn Console,
        extra: &[(&str, String)],
    ) -> Result<ExitCode, Failure> {
        let label = if text.trim().is_empty() {
            "Dashboard agent".to_owned()
        } else {
            Self::label("Dashboard agent", text)
        };
        Self::agent_tab(
            session,
            ctx,
            Role::Dashboard,
            &label,
            true,
            text,
            model,
            None,
            extra,
        )?;
        console.out(&format!("the dashboard agent opened in a new tab: {label}"));
        Ok(ExitCode::SUCCESS)
    }

    fn stdin() -> Result<String, Failure> {
        let mut text = String::new();
        std::io::stdin()
            .read_to_string(&mut text)
            .map_err(|e| Failure::new(1, e.to_string()))?;
        Ok(text)
    }

    fn label(prefix: &str, text: &str) -> String {
        let flat = Shared::collapse_whitespace(text);
        match flat.char_indices().nth(39) {
            Some((at, _)) => format!("{prefix}: {}…", &flat[..at]),
            None => format!("{prefix}: {flat}"),
        }
    }

    /// Saves the request and opens the agent in its own tab, running
    /// `_run-agent <role> <file>`; only one the user asked for takes focus.
    #[allow(clippy::too_many_arguments)]
    fn agent_tab(
        session: &Session,
        ctx: &Ctx<'_>,
        role: Role,
        label: &str,
        focus: bool,
        text: &str,
        model: Option<&str>,
        agent: Option<&str>,
        extra: &[(&str, String)],
    ) -> Result<(), Failure> {
        let agent = Launch::choose(session, role, agent)?.args();
        let file = AgentPane::request(ctx, text)?.display().to_string();
        let mut args = vec!["_run-agent", role.name(), &file];
        // Every master that starts opens it, for as long as there is something to upgrade.
        if !focus {
            args.push("--transient");
        }
        if let Some(model) = model {
            args.extend(["--model", model]);
        }
        args.extend(agent.iter().map(String::as_str));
        AgentTab::open(ctx, label, focus, extra, &args)
    }

    /// Opens the setup agent beside `block`.
    pub(super) fn setup_pane(
        session: &Session,
        ctx: &Ctx<'_>,
        block: &str,
        label: &str,
        text: &str,
        model: Option<&str>,
    ) -> Result<(), Failure> {
        let agent = Launch::choose(session, Role::Setup, None)?;
        let args: Vec<String> = model
            .into_iter()
            .flat_map(|model| ["--model".to_owned(), model.to_owned()])
            .chain(agent.args())
            .collect();
        AgentPane::open(ctx, block, Role::Setup.name(), label, text, &args)
    }

    /// `setup detect`: what the setup agent can offer, as JSON or a summary.
    pub(super) fn detect(
        session: &Session,
        ctx: &Ctx<'_>,
        json: bool,
    ) -> Result<ExitCode, Failure> {
        let sources = Self::get_sources(ctx)?;
        let detected = Self::get_detected(session, ctx, &sources)?;
        let mut detected =
            serde_json::to_value(&detected).map_err(|e| Failure::new(1, e.to_string()))?;
        detected["plugins"] = super::plugin::detect(session);
        let text = if json {
            serde_json::to_string_pretty(&detected)
        } else {
            serde_json::to_string(&detected)
        }
        .map_err(|e| Failure::new(1, e.to_string()))?;
        println!("{text}");
        Ok(ExitCode::SUCCESS)
    }

    pub(super) fn get_sources(ctx: &Ctx<'_>) -> Result<rexomp_config::Sources, Failure> {
        rexomp_config::Sources::from_process(Some(rexomp_config::Project {
            root: ctx.root.clone(),
            name: ctx.project.clone(),
        }))
        .ok_or_else(|| Failure::new(1, "no home directory"))
    }

    pub(super) fn get_detected(
        session: &Session,
        ctx: &Ctx<'_>,
        sources: &rexomp_config::Sources,
    ) -> Result<Detected, Failure> {
        let scripts = ProjectScripts::new(sources).ok_or_else(|| Failure::new(1, "no project"))?;
        Ok(Detect::run(&DetectInput {
            project: &ctx.project,
            root: &ctx.root,
            config: &session.config,
            config_home: &session.config_home,
            scripts: &scripts,
            runner: &System,
            deadline: session.config.timeouts().omp_config,
        }))
    }

    /// The extension's fallback when no core answers: record what must not be lost.
    pub(super) fn ext(ctx: &Ctx<'_>, method: &str, params: &str) -> Result<ExitCode, Failure> {
        let invalid = |e: serde_json::Error| Failure::new(1, format!("{method}: {e}"));
        match method {
            method::MASTER_REGISTER => {
                let register: MasterRegister = serde_json::from_str(params).map_err(invalid)?;
                let state = ctx.state()?;
                let known = state
                    .masters
                    .iter()
                    .find(|m| m.block == register.block)
                    .cloned();
                let (rex_session, window) = match &known {
                    Some(master) => (master.rex_session.clone(), master.window.clone()),
                    None => ctx
                        .rex
                        .block_inspect(&register.block)
                        .map(|place| (place.session_id, place.block.window_id))
                        .unwrap_or_default(),
                };
                let now = ctx.now();
                ctx.queue(Op::MasterStarted {
                    master: Master {
                        id: register.id,
                        block: register.block,
                        rex_session,
                        window,
                        pid: Some(register.pid),
                        pid_started: Process::started(register.pid),
                        session_file: register.session_file,
                        agent: None,
                        model: None,
                        effort: None,
                        defaults: None,
                        started_at: known.as_ref().map_or(now, |m| m.started_at),
                        last_active_at: now,
                        dashboard_block: None,
                    },
                })?;
            }
            method::AGENT_REPORT => {
                let report: AgentReport = serde_json::from_str(params).map_err(invalid)?;
                match (report.sub, report.slug, report.transcript) {
                    (Some(id), _, Some(transcript)) => {
                        ctx.queue(Op::SubTranscript {
                            id,
                            session: report.session,
                            transcript,
                        })?;
                    }
                    (None, Some(slug), Some(file)) => {
                        ctx.queue(Op::RexompTabTranscript { slug, file })?;
                    }
                    (None, None, Some(file)) => {
                        ctx.queue(Op::SideAgentTranscript {
                            block: report.block,
                            file,
                        })?;
                    }
                    _ => {}
                }
            }
            _ => return Err(Failure::new(1, format!("unknown method {method}"))),
        }
        Ok(ExitCode::SUCCESS)
    }
}
