//! `rexomp` (no arguments), `master`, `ask` and the agent launchers (§5.4, §10.1, §14):
//! every agent runs omp with the launch package (`-e`), its rendered role prompt and its model role.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use rexomp_client::lifecycle::agent_tab::AgentTab;
use rexomp_client::lifecycle::master::MasterCommand;
use rexomp_client::lifecycle::{Console, Ctx, Failure};
use rexomp_client::setup::{Detect, DetectInput, Detected};
use rexomp_config::SetupProgress;
use rexomp_config::scripts::ProjectScripts;
use rexomp_domain::ids::OpId;
use rexomp_domain::memory::MemoryKit;
use rexomp_domain::ops::Op;
use rexomp_domain::ports::{PortError, Rex};
use rexomp_domain::state::{Master, RexompTabStatus, State};
use rexomp_exec::{Cmd, Runner, System};
use rexomp_memory::Kit;
use rexomp_omp::agent::AgentCommand;
use rexomp_omp::package::LaunchPackage;
use rexomp_omp::prompt::{Prompt, PromptVars, Role};
use rexomp_omp::roles::{ModelRoles, RolesCache};
use rexomp_proto::rpc::{AgentReport, MasterRegister, method};
use rexomp_rex::RexCli;
use rexomp_store::atomic::Atomic;
use rexomp_store::clock::Millis;

use rexomp_core::session::Session;
use super::update::UpdateCli;

/// The index part of the master's prompt is capped like the extension's re-injection (§6.3).
const INDEX_MAX: usize = 2048;
/// `rex new` outside Rex, and `pane open` for the setup agent: short calls that return once the
/// pane exists.
const PANE_DEADLINE: Duration = Duration::from_secs(5);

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

    /// `$XDG_DATA_HOME/rexomp/omp/<version>-<hash>/`, beside the `rexomp` install and
    /// apart from 0.x's `~/.local/share/rexomp`.
    fn package(session: &Session) -> Result<PathBuf, Failure> {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| session.home.as_ref().map(|home| home.join(".local/share")))
            .ok_or_else(|| Failure::new(1, "no home directory"))?;
        LaunchPackage::ensure(&data.join("rexomp").join("omp"))
            .map_err(|e| Failure::new(1, format!("writing the omp launch package: {e}")))
    }

    fn prompt(
        session: &Session,
        ctx: &Ctx<'_>,
        role: Role,
        slug: &str,
        extra: &str,
    ) -> Result<PathBuf, Failure> {
        let bin = ctx
            .env
            .bin
            .file_name()
            .map_or_else(|| "rexomp".into(), |n| n.to_string_lossy().into_owned());
        let user = session.config.user();
        let wrap = session.config.wrap();
        let parent = match role {
            Role::RexompTab => ctx.rexomp_tab(&ctx.state()?, slug)?.parent,
            _ => None,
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
        };
        let mut text = Prompt::render(role, &vars, &session.config_home.join("rexomp"));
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
        let dir = ctx.dir.path().join("prompts");
        std::fs::create_dir_all(&dir).map_err(|e| Failure::new(1, e.to_string()))?;
        let file = dir.join(format!("{}.md", role.name()));
        if std::fs::read(&file).is_ok_and(|old| old == text.as_bytes()) {
            return Ok(file);
        }
        Atomic::write(&ctx.dir.tmp(), &file, text.as_bytes())
            .map_err(|e| Failure::new(1, e.to_string()))?;
        Ok(file)
    }

    /// `omp -e <package> --append-system-prompt <file> [--model m] [--config ask.yml]`.
    pub(super) fn omp(
        session: &Session,
        ctx: &Ctx<'_>,
        role: Role,
        slug: &str,
        model: Option<&str>,
        extra: &str,
    ) -> Result<Vec<String>, Failure> {
        let package = Self::package(session)?;
        let prompt = Self::prompt(session, ctx, role, slug, extra)?;
        let models = session.config.models();
        let configured = model.map_or_else(
            || match role {
                Role::Master => models.master.clone(),
                Role::RexompTab => models.rexomp_tab.clone(),
                Role::Ask => models.ask.clone(),
                Role::Setup => models.setup.clone(),
                Role::Dashboard => models.dashboard.clone(),
            },
            str::to_owned,
        );
        let mut argv = vec![
            "omp".to_owned(),
            "-e".to_owned(),
            package.display().to_string(),
            "--append-system-prompt".to_owned(),
            prompt.display().to_string(),
        ];
        if matches!(role, Role::Ask | Role::Setup | Role::Dashboard) {
            argv.extend([
                "--config".to_owned(),
                package.join("ask.yml").display().to_string(),
            ]);
        }
        let deadline = session.config.timeouts().omp_config;
        let cache = RolesCache::new(
            ctx.dir.path().join("cache").join("omp-roles.json"),
            &std::env::current_dir().unwrap_or_default(),
            ctx.clock.millis(),
        );
        let chosen = ModelRoles::model(&System, deadline, &configured, &cache);
        if let Some(model) = chosen {
            argv.extend(["--model".to_owned(), model]);
        }
        Ok(argv)
    }

    /// Becomes the agent (omp, or the test hook) with the role's environment; returns only on error.
    pub(super) fn exec(
        ctx: &Ctx<'_>,
        omp: Vec<String>,
        cwd: &Path,
        role: Role,
        vars: &[(&str, String)],
    ) -> Failure {
        let (program, mut command) = Self::command(ctx, omp, cwd, role, vars);
        let error = command.exec();
        Failure::new(1, format!("cannot run {program}: {error}"))
    }

    fn command(
        ctx: &Ctx<'_>,
        omp: Vec<String>,
        cwd: &Path,
        role: Role,
        vars: &[(&str, String)],
    ) -> (String, std::process::Command) {
        let argv = AgentCommand::from_env(omp);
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

pub(super) struct MasterCli;

impl MasterCli {
    /// `rexomp` with no arguments starts a fresh master, `rexomp resume` resumes the latest one
    /// (§5.4).
    pub(super) fn launch(
        session: &Session,
        ctx: &Ctx<'_>,
        resume: bool,
        model: Option<&str>,
        console: &mut dyn Console,
    ) -> Result<ExitCode, Failure> {
        if ctx.env.rex_block.is_some() {
            return Self::master(session, ctx, resume, model);
        }
        Self::open_session(ctx, resume, model, console)
    }

    /// Outside Rex: a new session for the project whose pane runs `master` (or `resume`), then
    /// shown in the app.
    fn open_session(
        ctx: &Ctx<'_>,
        resume: bool,
        model: Option<&str>,
        console: &mut dyn Console,
    ) -> Result<ExitCode, Failure> {
        let mut args = vec![
            "new".to_owned(),
            ctx.project.clone(),
            "-c".to_owned(),
            ctx.root.display().to_string(),
            "--json".to_owned(),
            "--".to_owned(),
            "env".to_owned(),
        ];
        args.extend(
            ctx.env
                .forward
                .iter()
                .map(|(key, value)| format!("{key}={value}")),
        );
        args.push(format!("REXOMP_STATE={}", ctx.dir.path().display()));
        args.extend([
            ctx.env.bin.display().to_string(),
            if resume { "resume" } else { "master" }.to_owned(),
        ]);
        args.extend(
            model
                .map(|m| ["--model".to_owned(), m.to_owned()])
                .into_iter()
                .flatten(),
        );
        let cmd = Cmd::new("rex", PANE_DEADLINE).args(args);
        let output = System
            .run(&cmd)
            .map_err(|e| Failure::new(1, e.to_string()))?;
        if !output.success() {
            return Err(Failure::new(
                1,
                format!("rex new failed: {}", output.stderr.trim()),
            ));
        }
        let created: serde_json::Value = serde_json::from_str(&output.stdout)
            .map_err(|e| Failure::new(1, format!("rex new: {e}")))?;
        let session = created["session_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let window = created["initial_windows"][0]["window_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let apps = ctx.rex.apps()?;
        match apps.first() {
            Some(app) => match ctx.rex.select(&app.client_id, &session, &window) {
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

    /// Turns this pane into a master: silent start, fresh unless `resume` asks for the latest
    /// master session (§10.1).
    pub(super) fn master(
        session: &Session,
        ctx: &Ctx<'_>,
        resume: bool,
        model: Option<&str>,
    ) -> Result<ExitCode, Failure> {
        let block = ctx
            .env
            .rex_block
            .clone()
            .ok_or_else(|| Failure::new(1, "run the master inside a Rex pane"))?;
        let state = ctx.state()?;
        let resume = resume
            .then(|| MasterCommand::resume_file(&state, &block))
            .flatten();
        let master = MasterCommand::register(ctx, &block, resume.clone())?;
        let _ = super::shared::Shared::nudge_core(ctx.dir, true);
        Self::rename(session, ctx, &master, &block);
        Launch::dashboard(ctx, &block);
        let mut omp = Launch::omp(
            session,
            ctx,
            Role::Master,
            "",
            model,
            &Self::memory_context(&state),
        )?;
        if let Some(file) = resume {
            omp.extend(["--resume".to_owned(), file]);
        }
        let on_open = match rexomp_config::get(session.config.tree(), &["inbox", "on_open"])
            .map(|n| &n.value)
        {
            Some(rexomp_config::Value::String(mode)) => mode.clone(),
            _ => "hold".to_owned(),
        };
        rexomp_config::migrate::write_all(&session.config_home)
            .into_iter()
            .chain(rexomp_tui::migrate::write_all(
                &session.config_home.join("rexomp").join("dashboard"),
            ))
            .for_each(|failure| eprintln!("rexomp: warning: {failure}"));
        let seen = SetupProgress::load(&session.config_home).seen;
        let upgrading = super::dashboard::get_upgrade_request(session).and_then(|(names, text)| {
            let version = env!("CARGO_PKG_VERSION");
            let label = match seen.as_deref() {
                Some(from) if from != version => {
                    format!("Dashboard agent: ⬆️ rexomp {from} → {version} · dashboard update")
                }
                _ => format!("Dashboard agent: ⬆️ rexomp {version} · dashboard update"),
            };
            Self::agent_tab(
                ctx,
                Role::Dashboard,
                &label,
                false,
                &text,
                None,
                &[("REXOMP_UPGRADE_TAB", "1".to_owned())],
            )
            .map_err(|failure| eprintln!("rexomp: warning: {}", failure.message))
            .ok()
            .map(|()| names)
        });
        // Display-only lines for the master (§20.3): a receipt warning, what's new.
        let notices = UpdateCli::notices(&session.config, &session.config_home)
            .into_iter()
            .chain(upgrading.map(|names| {
                format!(
                    "Dashboard update: rexomp is upgrading the {} template(s) in its own tab, automatically; nothing to do. `rexomp dashboard undo` restores the previous version.",
                    names.join(", ")
                )
            }))
            .collect::<Vec<_>>()
            .join("\n");
        if seen.is_none() {
            let _ = super::onboard::save_seen(session)
                .map_err(|error| eprintln!("rexomp: warning: {error}"));
        }
        let (program, mut command) = Launch::command(
            ctx,
            omp,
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
        let code = {
            use std::os::unix::process::ExitStatusExt;
            status
                .code()
                .or_else(|| status.signal().map(|signal| 128 + signal))
                .unwrap_or(1)
        };
        Ok(ExitCode::from(u8::try_from(code).unwrap_or(1)))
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
                "usage: rexomp ask [--model <model>] -- <text>   (or the text on stdin)",
            ));
        }
        let label = Self::label("Ask", &text);
        Self::agent_tab(ctx, Role::Ask, &label, true, &text, model, &[])?;
        console.out(&format!("ask opened in a new tab: {label}"));
        Ok(ExitCode::SUCCESS)
    }

    /// `rexomp setup`: the setup agent in a pane beside this one; without a request it
    /// inspects and proposes.
    pub(super) fn setup(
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
        Self::agent_pane(ctx, Role::Setup, &label, &text, model)?;
        console.out(&format!("setup opened beside this pane: {label}"));
        Ok(ExitCode::SUCCESS)
    }

    /// `rexomp dashboard edit`: the dashboard agent in its own tab (§18.6); without a request it
    /// proposes ideas.
    pub(super) fn dashboard(
        ctx: &Ctx<'_>,
        model: Option<&str>,
        text: &str,
        console: &mut dyn Console,
    ) -> Result<ExitCode, Failure> {
        let label = if text.trim().is_empty() {
            "Dashboard agent".to_owned()
        } else {
            Self::label("Dashboard agent", text)
        };
        Self::agent_tab(ctx, Role::Dashboard, &label, true, text, model, &[])?;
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
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        match flat.char_indices().nth(39) {
            Some((at, _)) => format!("{prefix}: {}…", &flat[..at]),
            None => format!("{prefix}: {flat}"),
        }
    }

    /// Saves the request and opens the agent in its own tab, running
    /// `_run-agent <role> <file>`; only one the user asked for takes focus.
    fn agent_tab(
        ctx: &Ctx<'_>,
        role: Role,
        label: &str,
        focus: bool,
        text: &str,
        model: Option<&str>,
        extra: &[(&str, String)],
    ) -> Result<(), Failure> {
        let file = Self::request(ctx, text)?.display().to_string();
        let mut args = vec!["_run-agent", role.name(), &file];
        if let Some(model) = model {
            args.extend(["--model", model]);
        }
        AgentTab::open(ctx, label, focus, extra, &args)
    }

    fn agent_pane(
        ctx: &Ctx<'_>,
        role: Role,
        label: &str,
        text: &str,
        model: Option<&str>,
    ) -> Result<(), Failure> {
        let block = ctx
            .env
            .rex_block
            .clone()
            .ok_or_else(|| Failure::new(1, format!("{} runs in a Rex pane", role.name())))?;
        Self::open_agent_pane(ctx, &block, role, label, text, model)
    }

    /// Saves the request and opens a pane stacked with the anchor, running
    /// `_run-agent <role> <file>`.
    pub(super) fn open_agent_pane(
        ctx: &Ctx<'_>,
        block: &str,
        role: Role,
        label: &str,
        text: &str,
        model: Option<&str>,
    ) -> Result<(), Failure> {
        let file = Self::request(ctx, text)?;
        let argv = [
            ctx.env.bin.display().to_string(),
            "_run-agent".to_owned(),
            role.name().to_owned(),
            file.display().to_string(),
        ]
        .into_iter()
        .chain(
            model
                .into_iter()
                .flat_map(|model| ["--model".to_owned(), model.to_owned()]),
        );
        let key = file
            .file_stem()
            .map(|id| format!("{}-{}", role.name(), id.to_string_lossy()))
            .unwrap_or_default();
        Self::open_pane(ctx, block, "ask", role.name(), &key, label, argv)
    }

    /// The request of an agent, in `asks/<id>.md`.
    fn request(ctx: &Ctx<'_>, text: &str) -> Result<PathBuf, Failure> {
        let id = OpId::next(ctx.now(), fastrand::u128(..), None).to_string();
        let dir = ctx.dir.path().join("asks");
        std::fs::create_dir_all(&dir).map_err(|e| Failure::new(1, e.to_string()))?;
        let file = dir.join(format!("{id}.md"));
        Atomic::create_new(&ctx.dir.tmp(), &file, text.as_bytes())
            .map_err(|e| Failure::new(1, e.to_string()))?;
        Ok(file)
    }

    pub(super) fn open_pane(
        ctx: &Ctx<'_>,
        block: &str,
        kind: &str,
        name: &str,
        key: &str,
        label: &str,
        argv: impl IntoIterator<Item = String>,
    ) -> Result<(), Failure> {
        let bin = ctx.env.bin.display().to_string();
        let args = [
            "pane", "open", "--kind", kind, "--label", label, "--key", key, "--", "env",
        ]
        .into_iter()
        .map(str::to_owned)
        .chain(
            ctx.env
                .forward
                .iter()
                .map(|(key, value)| format!("{key}={value}")),
        )
        .chain([
            format!("REXOMP_STATE={}", ctx.dir.path().display()),
            format!("REXOMP_ROOT_PATH={}", ctx.root.display()),
            format!("REXOMP_MASTER_BLOCK={block}"),
        ])
        .chain(argv);
        let output = System
            .run(&Cmd::new(&bin, PANE_DEADLINE).args(args))
            .map_err(|e| Failure::new(1, e.to_string()))?;
        if output.success() {
            Ok(())
        } else {
            Err(Failure::new(
                1,
                format!("could not open the {name} pane: {}", output.stderr.trim()),
            ))
        }
    }

    /// An ask, setup or dashboard agent's process: omp on the main checkout with that role and
    /// its guard.
    pub(super) fn run_agent(
        session: &Session,
        ctx: &Ctx<'_>,
        role: &str,
        file: &Path,
        model: Option<&str>,
    ) -> Result<ExitCode, Failure> {
        let role = match role {
            "ask" => Role::Ask,
            "setup" => Role::Setup,
            "dashboard" => Role::Dashboard,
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
        let mut omp = Launch::omp(session, ctx, role, "", model, &extra)?;
        omp.extend(["--".to_owned(), text]);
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
        Err(Launch::exec(ctx, omp, &ctx.root, role, &vars))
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
                        omp_session_file: register.omp_session_file,
                        started_at: known.as_ref().map_or(now, |m| m.started_at),
                        last_active_at: now,
                        dashboard_block: None,
                    },
                })?;
            }
            method::AGENT_REPORT => {
                let report: AgentReport = serde_json::from_str(params).map_err(invalid)?;
                if let (Some(slug), Some(file)) = (report.slug, report.transcript) {
                    ctx.queue(Op::RexompTabTranscript { slug, file })?;
                }
            }
            _ => return Err(Failure::new(1, format!("unknown method {method}"))),
        }
        Ok(ExitCode::SUCCESS)
    }
}
