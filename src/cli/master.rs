//! `rexomp` (no arguments), `master`, `ask` and the agent launchers (§5.4, §10.1, §14):
//! every agent runs omp with the launch package (`-e`), its rendered role prompt and its model role.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rexomp_agent::agent::AgentCommand;
use rexomp_agent::omp::roles::RolesCache;
use rexomp_agent::prompt::{Prompt, PromptVars, Role};
use rexomp_agent::subagents::{
    Access, CALLER_ENV, Entry, NATIVE_REFUSAL_ENV, NO_NESTING, Rule, SUB_ENV, SubVars, Subagents,
};
use rexomp_agent::{Agent, AgentKind, ModelArgs, ModelSettings, Start};
use rexomp_client::agent::AgentChoice;
use rexomp_client::lifecycle::agent_pane::AgentPane;
use rexomp_client::lifecycle::agent_tab::AgentTab;
use rexomp_client::lifecycle::master::MasterCommand;
use rexomp_client::lifecycle::{Console, Ctx, Failure};
use rexomp_client::setup::{Detect, DetectInput, Detected};
use rexomp_config::scripts::ProjectScripts;
use rexomp_config::{SetupProgress, SubagentUse};
use rexomp_domain::memory::MemoryKit;
use rexomp_domain::ops::Op;
use rexomp_domain::ports::{PortError, Rex};
use rexomp_domain::state::{Master, RexompTabStatus, State};
use rexomp_exec::System;
use rexomp_exec::atomic::Atomic;
use rexomp_memory::Kit;
use rexomp_proto::rpc::{AgentReport, MasterRegister, method};
use rexomp_rex::RexCli;
use rexomp_store::clock::Millis;
use rexomp_store::triggers::TriggerRecord;

use super::lifecycle::MasterArgs;
use super::sandbox::SubRights;
use super::shared::Shared;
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

    /// The subagents a `role` agent may start; `None` when none is enabled, and for a subagent.
    fn subagents(config: &rexomp_config::Subagents, role: Role) -> Option<Subagents<'_>> {
        let rule = match config.usage {
            SubagentUse::Prefer => Rule::Prefer,
            SubagentUse::Only => Rule::Only,
            SubagentUse::Ask => Rule::Ask,
            SubagentUse::Off => return None,
        };
        let entries: Vec<Entry<'_>> = config
            .enabled()
            .map(|(name, def)| Entry {
                name,
                description: &def.description,
                write: def.write,
            })
            .collect();
        (role != Role::Sub && !entries.is_empty()).then_some(Subagents {
            rule,
            entries,
            // As `SubRights::of` decides it from the records.
            read_only: role != Role::RexompTab,
        })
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
        sub: Option<&SubLaunch<'_>>,
    ) -> Result<PathBuf, Failure> {
        let bin = Self::bin(ctx);
        let config = session.config.subagents();
        let subagents = Self::subagents(&config, role);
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
            subagents: subagents.as_ref(),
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
        // Two subagents may start at once, each with its own prompt.
        let (dir, name) = match sub {
            Some(sub) => (
                ctx.dir.path().join("subs").join(sub.id),
                "prompt.md".to_owned(),
            ),
            None => (
                ctx.dir.path().join("prompts"),
                format!("{}.md", role.name()),
            ),
        };
        std::fs::create_dir_all(&dir).map_err(|e| Failure::new(1, e.to_string()))?;
        let file = dir.join(name);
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

    /// `kind`'s argv for `role`, started as `start`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn argv(
        session: &Session,
        ctx: &Ctx<'_>,
        kind: AgentKind,
        role: Role,
        slug: &str,
        model: Option<&str>,
        extra: &str,
        start: Start<'_>,
    ) -> Result<Vec<String>, Failure> {
        let agent = kind.agent();
        let package = Self::package(session, agent)?;
        let prompt = Self::prompt(session, ctx, agent, &package, role, slug, extra, None)?;
        let models = session.config.models();
        let omp = match role {
            Role::Master => models.master,
            Role::RexompTab => models.rexomp_tab,
            Role::Ask => models.ask,
            Role::Setup => models.setup,
            Role::Dashboard => models.dashboard,
            Role::Trigger => models.trigger,
            Role::Sub => return Err(Failure::new(1, "a subagent has its own launch")),
        };
        let configured = ModelArgs {
            model: session.config.agent_model(kind.name(), role.name()),
            effort: session.config.agent_effort(kind.name(), role.name()),
        };
        let chosen = Self::model(session, ctx, agent, model, &omp, configured);
        let config = session.config.subagents();
        let native_off =
            Self::subagents(&config, role).is_some_and(|subagents| subagents.rule == Rule::Only);
        Ok(agent.argv(&rexomp_agent::Launch {
            role,
            package: &package,
            prompt: &prompt,
            model: chosen.model.as_deref(),
            effort: chosen.effort.as_deref(),
            unattended: matches!(
                role,
                Role::Ask | Role::Setup | Role::Dashboard | Role::Trigger
            ),
            native_subagents: !native_off,
            start,
        }))
    }

    fn model(
        session: &Session,
        ctx: &Ctx<'_>,
        agent: &dyn Agent,
        requested: Option<&str>,
        omp: &str,
        configured: ModelArgs,
    ) -> ModelArgs {
        let cache = RolesCache::new(
            ctx.dir.path().join("cache").join("omp-roles.json"),
            &std::env::current_dir().unwrap_or_default(),
            ctx.clock.millis(),
        );
        agent.model(&ModelSettings {
            requested,
            omp,
            configured,
            runner: &System,
            deadline: session.config.timeouts().omp_config,
            cache: &cache,
        })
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
        let prompt = Self::prompt(session, ctx, agent, &package, Role::Sub, "", "", Some(sub))?;
        let configured = ModelArgs {
            model: None,
            effort: sub.effort.map(str::to_owned),
        };
        let chosen = Self::model(session, ctx, agent, sub.model, "", configured);
        Ok(agent.argv(&rexomp_agent::Launch {
            role: Role::Sub,
            package: &package,
            prompt: &prompt,
            model: chosen.model.as_deref(),
            effort: chosen.effort.as_deref(),
            // One that may write asks what its caller's harness would ask: the sandbox does not
            // hold what leaves by the network.
            unattended: sub.rights.is_read_only(),
            native_subagents: false,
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

    /// The environment of an agent told of subagents; empty for every other one.
    fn caller_vars(session: &Session, ctx: &Ctx<'_>, role: Role) -> Vec<(&'static str, String)> {
        let config = session.config.subagents();
        let Some(subagents) = Self::subagents(&config, role) else {
            return Vec::new();
        };
        std::iter::once((CALLER_ENV, "1".to_owned()))
            .chain(
                subagents
                    .native_refusal(&Self::bin(ctx))
                    .map(|refusal| (NATIVE_REFUSAL_ENV, refusal)),
            )
            .collect()
    }

    /// Becomes the agent (omp, or the test hook) with the role's environment; returns only on error.
    pub(super) fn exec(
        session: &Session,
        ctx: &Ctx<'_>,
        agent: Vec<String>,
        cwd: &Path,
        role: Role,
        vars: &[(&str, String)],
    ) -> Failure {
        let (program, mut command) = Self::command(session, ctx, agent, cwd, role, vars);
        let error = command.exec();
        Failure::new(1, format!("cannot run {program}: {error}"))
    }

    fn command(
        session: &Session,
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
            .env("REXOMP_CONFIG_DIR", &ctx.env.config_dir)
            .envs(Self::caller_vars(session, ctx, role));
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
        model: Option<&'a str>,
    },
    Resume {
        model: Option<&'a str>,
    },
}

impl<'a> Opening<'a> {
    pub(super) fn fresh(args: &'a MasterArgs) -> Opening<'a> {
        Opening::Fresh {
            agent: args.agent.as_deref(),
            model: args.model.as_deref(),
        }
    }
}

/// The master to start: the session it resumes, if any, its agent and the model asked for it.
struct Opened {
    session_file: Option<String>,
    agent: AgentKind,
    /// `--agent` for a new master in another pane; none when nobody named one, or on a resume.
    agent_args: Vec<String>,
    model: Option<String>,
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
        if ctx.env.rex_block.is_some() {
            return Self::master(session, ctx, opening);
        }
        let opened = Self::open(session, &ctx.state()?, opening, "")?;
        let (command, agent, model) = match opening {
            Opening::Fresh { model, .. } => ("master", opened.agent_args, model),
            Opening::Resume { model } => ("resume", Vec::new(), model),
        };
        let args = std::iter::once(command.to_owned())
            .chain(agent)
            .chain(
                model
                    .into_iter()
                    .flat_map(|model| ["--model".to_owned(), model.to_owned()]),
            )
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
        let state = ctx.state()?;
        let Opened {
            session_file,
            agent: kind,
            model,
            ..
        } = Self::open(session, &state, opening, &block)?;
        let master =
            MasterCommand::register(ctx, &block, session_file.clone(), kind, model.clone())?;
        match super::trigger::TriggerCli::files(session).clear_temp() {
            Ok(ids) => ids
                .iter()
                .filter_map(|id| TriggerRecord::remove(ctx.dir, id).err())
                .for_each(|error| eprintln!("rexomp: warning: {error}")),
            Err(error) => {
                eprintln!("rexomp: warning: temporary triggers not cleared: {error}")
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
        let argv = Launch::argv(
            session,
            ctx,
            kind,
            Role::Master,
            "",
            model.as_deref(),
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
        let (program, mut command) = Launch::command(
            session,
            ctx,
            argv,
            &ctx.root,
            Role::Master,
            &[
                ("REXOMP_INBOX_ON_OPEN", on_open),
                ("REXOMP_NOTICES", notices),
            ],
        );
        let status = rexomp_exec::Attached::status(&mut command)
            .map_err(|error| Failure::new(1, format!("cannot run {program}: {error}")))?;
        if let Ok(state) = ctx.state() {
            for pane in state.panes.iter().filter(|pane| pane.anchor == block) {
                let _ = ctx.rex.block_close(&pane.block);
            }
        }
        println!("rexomp: run `rexomp resume` to resume this session");
        let code = rexomp_exec::exit_code(status);
        Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)))
    }

    /// A resumed session keeps the agent and model it was started with, unless `--model` names
    /// another one.
    fn open(
        session: &Session,
        state: &State,
        opening: Opening<'_>,
        block: &str,
    ) -> Result<Opened, Failure> {
        let (resumed, flag, model) = match opening {
            Opening::Fresh { agent, model } => (None, agent, model),
            Opening::Resume { model } => (MasterCommand::resume_from(state, block), None, model),
        };
        let model = model.map(str::to_owned);
        let Some(master) = resumed else {
            let choice = Launch::choose(session, Role::Master, flag)?;
            return Ok(Opened {
                session_file: None,
                agent: choice.kind,
                agent_args: choice.args(),
                model,
            });
        };
        let agent = AgentKind::recorded(master.agent.as_deref()).map_err(|error| {
            Failure::new(
                1,
                format!(
                    "{error}, so the last master cannot be resumed; start a new one with `rexomp`"
                ),
            )
        })?;
        Ok(Opened {
            session_file: master.session_file.clone(),
            agent,
            agent_args: Vec::new(),
            model: model.or_else(|| master.model.clone()),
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

    /// An ask, setup, dashboard or trigger agent's process: omp with that role and its guard, on
    /// the main checkout unless `cwd` names another directory.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn run_agent(
        session: &Session,
        ctx: &Ctx<'_>,
        role: &str,
        file: &Path,
        model: Option<&str>,
        agent: Option<&str>,
        cwd: Option<&Path>,
        trigger: Option<&str>,
    ) -> Result<ExitCode, Failure> {
        let role = match role {
            "ask" => Role::Ask,
            "setup" => Role::Setup,
            "dashboard" => Role::Dashboard,
            "trigger" => Role::Trigger,
            other => return Err(Failure::new(1, format!("unknown agent role {other}"))),
        };
        let text = std::fs::read_to_string(file)
            .map_err(|e| Failure::new(1, format!("{}: {e}", file.display())))?;
        let text = match (role, text.trim().is_empty()) {
            (Role::Setup, true) => {
                "No request: detect what can be set up and propose it.".to_owned()
            }
            (Role::Dashboard, true) => {
                "No request: look at the dashboard and its sources, and propose three useful changes.".to_owned()
            }
            _ => text,
        };
        let extra = if role == Role::Dashboard {
            super::dashboard::agent_context(session)
        } else {
            String::new()
        };
        let argv = Launch::argv(
            session,
            ctx,
            Launch::choose(session, role, agent)?.kind,
            role,
            "",
            model,
            &extra,
            Start::New {
                message: Some(text.as_str()),
            },
        )?;
        // The setup agent's subagents and services open in the master's grid; an ask or
        // dashboard agent's in its own tab.
        let anchor = match role {
            Role::Setup => std::env::var("REXOMP_MASTER_BLOCK").unwrap_or_default(),
            _ => ctx.env.rex_block.clone().unwrap_or_default(),
        };
        let mut vars = vec![("REXOMP_ANCHOR_BLOCK", anchor)];
        // `rexomp report` names the ask by its request id, so the master can read the request.
        if let (Role::Ask, Some(id)) = (role, file.file_stem()) {
            vars.push(("REXOMP_ASK", id.to_string_lossy().into_owned()));
        }
        vars.extend(trigger.map(|id| ("REXOMP_TRIGGER", id.to_owned())));
        Err(Launch::exec(
            session,
            ctx,
            argv,
            cwd.unwrap_or(&ctx.root),
            role,
            &vars,
        ))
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
                        session_file: register.session_file,
                        agent: None,
                        model: None,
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
                    _ => {}
                }
            }
            _ => return Err(Failure::new(1, format!("unknown method {method}"))),
        }
        Ok(ExitCode::SUCCESS)
    }
}
