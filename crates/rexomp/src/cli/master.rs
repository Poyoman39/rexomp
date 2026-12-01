//! `rexomp-next` (no arguments), `master`, `ask` and the agent launchers (§5.4, §10.1, §14):
//! every agent runs omp with the launch package (`-e`), its rendered role prompt and its model role.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use rexomp_client::lifecycle::master::{Focused, MasterCommand};
use rexomp_client::lifecycle::{Console, Ctx, Failure};
use rexomp_domain::ids::OpId;
use rexomp_domain::memory::MemoryKit;
use rexomp_domain::ops::Op;
use rexomp_domain::state::{Master, State, WorkerStatus};
use rexomp_exec::{Cmd, Runner, System};
use rexomp_memory::Kit;
use rexomp_omp::agent::AgentCommand;
use rexomp_omp::package::LaunchPackage;
use rexomp_omp::prompt::{Prompt, PromptVars, Role};
use rexomp_omp::roles::ModelRoles;
use rexomp_proto::rpc::{AgentReport, MasterRegister, method};
use rexomp_store::atomic::Atomic;
use rexomp_store::clock::SystemClock;
use rexomp_store::import::EclipsImport;

use super::lifecycle::Session;

/// The index part of the master's prompt is capped like the extension's re-injection (§6.3).
const INDEX_MAX: usize = 2048;
/// `rex new` outside Rex, and `pane open` for an ask: short calls that return once the pane exists.
const PANE_DEADLINE: Duration = Duration::from_secs(5);

pub(super) struct Launch;

impl Launch {
    /// `$XDG_DATA_HOME/rexomp-next/omp/<version>-<hash>/`, beside the `rexomp-next` install and
    /// apart from 0.x's `~/.local/share/rexomp`.
    fn package(session: &Session) -> Result<PathBuf, Failure> {
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| session.home.as_ref().map(|home| home.join(".local/share")))
            .ok_or_else(|| Failure::new(1, "no home directory"))?;
        LaunchPackage::ensure(&data.join("rexomp-next").join("omp"))
            .map_err(|e| Failure::new(1, format!("writing the omp launch package: {e}")))
    }

    fn prompt(
        session: &Session,
        ctx: &Ctx<'_>,
        role: Role,
        slug: &str,
        extra: &str,
    ) -> Result<PathBuf, Failure> {
        let bin = ctx.env.bin.file_name().map_or_else(
            || "rexomp-next".into(),
            |n| n.to_string_lossy().into_owned(),
        );
        let user = session.config.user();
        let vars = PromptVars {
            user_name: &user.name,
            language: &user.language,
            project: &ctx.project,
            root: &ctx.root.display().to_string(),
            memory: &ctx.dir.memory().display().to_string(),
            bin: &bin,
            slug,
        };
        let mut text = Prompt::render(role, &vars, &session.config_home.join("rexomp"));
        text.push_str(extra);
        let dir = ctx.dir.path().join("prompts");
        std::fs::create_dir_all(&dir).map_err(|e| Failure::new(1, e.to_string()))?;
        let file = dir.join(format!("{}.md", role.name()));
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
                Role::Master => models.master,
                Role::Worker => models.worker,
                Role::Ask => models.ask,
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
        if role == Role::Ask {
            argv.extend([
                "--config".to_owned(),
                package.join("ask.yml").display().to_string(),
            ]);
        }
        if let Some(model) =
            ModelRoles::model(&System, session.config.timeouts().omp_config, &configured)
        {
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
            .env("REXOMP_SOCKET", ctx.dir.socket());
        for (key, value) in vars {
            command.env(key, value);
        }
        let error = command.exec();
        Failure::new(1, format!("cannot run {}: {error}", argv[0]))
    }
}

pub(super) struct MasterCli;

impl MasterCli {
    /// `rexomp-next` with no arguments: "take me to my project" (§5.4).
    pub(super) fn launch(
        session: &Session,
        ctx: &Ctx<'_>,
        console: &mut dyn Console,
    ) -> Result<ExitCode, Failure> {
        Self::first_launch(session, ctx, console);
        let state = ctx.state()?;
        if let Some(master) = MasterCommand::live(&state, ctx.env.rex_block.as_deref())
            .into_iter()
            .next()
        {
            Self::focus(ctx, master, console)?;
            return Ok(ExitCode::SUCCESS);
        }
        if ctx.env.rex_block.is_some() {
            return Self::master(session, ctx, false, None, console);
        }
        Self::open_session(ctx, console)
    }

    fn focus(ctx: &Ctx<'_>, master: Master, console: &mut dyn Console) -> Result<(), Failure> {
        if let Focused::Selected(master) = MasterCommand::focus(ctx, master, console)? {
            console.out(&format!(
                "rexomp: showing the master of {} ({})",
                ctx.project, master.window
            ));
        }
        Ok(())
    }

    /// Outside Rex: a new session for the project whose pane runs `master`, then shown in the app.
    fn open_session(ctx: &Ctx<'_>, console: &mut dyn Console) -> Result<ExitCode, Failure> {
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
        args.extend([ctx.env.bin.display().to_string(), "master".to_owned()]);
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
            Some(app) => {
                ctx.rex.select(&app.client_id, &session, &window)?;
                console.out(&format!(
                    "rexomp: opened {} in a new Rex session",
                    ctx.project
                ));
            }
            None => console.out(&format!(
                "rexomp: started {} in Rex session {session}; no Rex app is connected",
                ctx.project
            )),
        }
        Ok(ExitCode::SUCCESS)
    }

    /// The first launch imports eclips' state once, read-only (§6.6).
    fn first_launch(session: &Session, ctx: &Ctx<'_>, console: &mut dyn Console) {
        let xdg = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from);
        let Some(source) = EclipsImport::source(&ctx.project, xdg, session.home.clone()) else {
            return;
        };
        match EclipsImport::first_launch(ctx.dir, &source, &Kit, &SystemClock, &ctx.client) {
            Ok(Some(report)) => console.out(&format!(
                "rexomp: imported eclips state from {} ({} items; eclips was not changed)",
                source.display(),
                report.items.len()
            )),
            Ok(None) => {}
            Err(error) => console.warn(&format!("rexomp: eclips import skipped: {error}")),
        }
    }

    /// Turns this pane into a master: silent start, resuming the latest master session (§10.1).
    pub(super) fn master(
        session: &Session,
        ctx: &Ctx<'_>,
        new: bool,
        model: Option<&str>,
        console: &mut dyn Console,
    ) -> Result<ExitCode, Failure> {
        let block = ctx
            .env
            .rex_block
            .clone()
            .ok_or_else(|| Failure::new(1, "run the master inside a Rex pane"))?;
        Self::first_launch(session, ctx, console);
        let state = ctx.state()?;
        let resume = (!new)
            .then(|| MasterCommand::resume_file(&state, &block))
            .flatten();
        let master = MasterCommand::register(ctx, &block, resume.clone())?;
        let _ = super::shared::Shared::nudge_core(ctx.dir, true);
        let _ = ctx
            .rex
            .window_rename(&master.rex_session, &master.window, "master");
        let _ = ctx.rex.block_rename(&block, "rexomp:master");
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
        Err(Launch::exec(ctx, omp, &ctx.root, Role::Master, &[]))
    }

    /// The memory index and the work in flight, appended to the master's prompt (§6.3).
    fn memory_context(state: &State) -> String {
        let mut index = Kit.index(state);
        if index.len() > INDEX_MAX {
            let cut = index[..INDEX_MAX].rfind('\n').unwrap_or(INDEX_MAX);
            index.truncate(cut);
            index.push_str("\n… (index truncated; read README.md in the memory dir)");
        }
        let workers: Vec<_> = state
            .workers
            .iter()
            .filter(|w| w.status != WorkerStatus::Wrapped)
            .cloned()
            .collect();
        format!(
            "\n## Memory index\n\n{index}\n\n## In flight\n\n{}",
            Kit.in_flight(&workers)
        )
    }

    /// `rexomp-next ask`: an agent pane beside the master that answers on the main checkout.
    pub(super) fn ask(
        ctx: &Ctx<'_>,
        model: Option<&str>,
        text: Vec<String>,
        console: &mut dyn Console,
    ) -> Result<ExitCode, Failure> {
        if ctx.env.role.as_deref() != Some("master") {
            return Err(Failure::new(1, "ask is for the rexomp master"));
        }
        let block = ctx
            .env
            .rex_block
            .clone()
            .ok_or_else(|| Failure::new(1, "ask runs in the master's pane"))?;
        let text = if text.is_empty() {
            let mut stdin = String::new();
            std::io::stdin()
                .read_to_string(&mut stdin)
                .map_err(|e| Failure::new(1, e.to_string()))?;
            stdin
        } else {
            text.join(" ")
        };
        if text.trim().is_empty() {
            return Err(Failure::new(
                1,
                "usage: rexomp-next ask [--model <model>] -- <text>   (or the text on stdin)",
            ));
        }
        let id = OpId::next(ctx.now(), fastrand::u128(..), None).to_string();
        let dir = ctx.dir.path().join("asks");
        std::fs::create_dir_all(&dir).map_err(|e| Failure::new(1, e.to_string()))?;
        let file = dir.join(format!("{id}.md"));
        Atomic::create_new(&ctx.dir.tmp(), &file, text.as_bytes())
            .map_err(|e| Failure::new(1, e.to_string()))?;
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let label = match flat.char_indices().nth(39) {
            Some((at, _)) => format!("Ask: {}…", &flat[..at]),
            None => format!("Ask: {flat}"),
        };
        let bin = ctx.env.bin.display().to_string();
        let mut args = vec![
            "pane".to_owned(),
            "open".to_owned(),
            "--kind".to_owned(),
            "ask".to_owned(),
            "--label".to_owned(),
            label.clone(),
            "--key".to_owned(),
            format!("ask-{id}"),
            "--".to_owned(),
            "env".to_owned(),
        ];
        args.extend(
            ctx.env
                .forward
                .iter()
                .map(|(key, value)| format!("{key}={value}")),
        );
        args.extend([
            format!("REXOMP_STATE={}", ctx.dir.path().display()),
            format!("REXOMP_ROOT_PATH={}", ctx.root.display()),
            format!("REXOMP_MASTER_BLOCK={block}"),
            bin.clone(),
            "_run-ask".to_owned(),
            file.display().to_string(),
        ]);
        if let Some(model) = model {
            args.extend(["--model".to_owned(), model.to_owned()]);
        }
        let output = System
            .run(&Cmd::new(&bin, PANE_DEADLINE).args(args))
            .map_err(|e| Failure::new(1, e.to_string()))?;
        if !output.success() {
            return Err(Failure::new(
                1,
                format!("could not open the ask pane: {}", output.stderr.trim()),
            ));
        }
        console.out(&format!("ask opened in the master tab: {label}"));
        Ok(ExitCode::SUCCESS)
    }

    /// The ask pane's process: omp on the main checkout with the ask role and its guard.
    pub(super) fn run_ask(
        session: &Session,
        ctx: &Ctx<'_>,
        file: &Path,
        model: Option<&str>,
    ) -> Result<ExitCode, Failure> {
        let text = std::fs::read_to_string(file)
            .map_err(|e| Failure::new(1, format!("{}: {e}", file.display())))?;
        let mut omp = Launch::omp(session, ctx, Role::Ask, "", model, "")?;
        omp.extend(["--".to_owned(), text]);
        // Its own subagents and services open in the master's grid, not beside this pane.
        let anchor = std::env::var("REXOMP_MASTER_BLOCK").unwrap_or_default();
        Err(Launch::exec(
            ctx,
            omp,
            &ctx.root,
            Role::Ask,
            &[("REXOMP_ANCHOR_BLOCK", anchor)],
        ))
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
                    ctx.queue(Op::WorkerTranscript { slug, file })?;
                }
            }
            _ => return Err(Failure::new(1, format!("unknown method {method}"))),
        }
        Ok(ExitCode::SUCCESS)
    }
}
