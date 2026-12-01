//! `rexomp-next dashboard …` (§17, §18): the dashboard and Work pane bands, and the commands the
//! `/rx-dashboard` agent edits them with. Built-in sources and action effects live here; the
//! renderer in `rexomp-tui` knows only definitions.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Subcommand;
use rexomp_client::health::CoreHealth;
use rexomp_client::lifecycle::init::InitFiles;
use rexomp_client::lifecycle::{Console, Failure};
use rexomp_client::rpc::Core;
use rexomp_config::history::Versioned;
use rexomp_config::scripts::{ProjectScripts, ScriptName};
use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::ports::{Gh, PrState, Rex};
use rexomp_domain::state::{State, Worker, WorkerStatus};
use rexomp_exec::{Cmd, Detached, Runner, System};
use rexomp_gh::GhCli;
use rexomp_memory::Kit;
use rexomp_rex::RexCli;
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::inbox::Inbox;
use rexomp_store::overlay::Overlay;
use rexomp_store::paths::StateDir;
use rexomp_tui::button::{self, Look};
use rexomp_tui::dashboard::Request;
use rexomp_tui::data::SourceData;
use rexomp_tui::def::{self, BUILTINS, Definitions};
use rexomp_tui::shell::{self, CommandRunner, Host, ShellConfig};
use serde_json::{Value, json};

use super::lifecycle::Session;
use super::master::MasterCli;

/// `omp usage` and `deploy.sh` are slow and rate-limited: every 10 minutes (eclips).
const SLOW: Duration = Duration::from_secs(600);
const DEPLOY_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Subcommand)]
pub enum DashboardCommand {
    /// Run a band: the dashboard (master) or the Work pane of a worker.
    Run {
        #[arg(long, default_value = "master")]
        view: String,
        #[arg(long)]
        slug: Option<String>,
    },
    /// Print a view once as plain text, its sources fetched now.
    Render {
        #[arg(long, default_value = "master")]
        view: String,
        #[arg(long)]
        slug: Option<String>,
        #[arg(long, default_value_t = 120)]
        width: u16,
        #[arg(long, default_value_t = 30)]
        height: u16,
        /// The staged definition instead of the live one.
        #[arg(long)]
        staging: bool,
    },
    /// Validate the staged definition (or the live one): schema, a dry run of every command
    /// source, and a render at 80, 130 and 200 columns.
    Check {
        #[arg(long)]
        live: bool,
    },
    /// Copy the staged definition into place, keeping the previous version; refused unless
    /// `check` passes.
    Apply,
    /// Restore the previous version of the definition.
    Undo,
    /// Previous versions, newest first.
    History,
    /// The changes of the last apply (or undo).
    Diff,
    /// Record something the dashboard cannot express yet, for the user to turn into a request.
    Gap {
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Widgets, options, formats, styles, actions and sources a definition may use.
    Schema,
    /// Every source, with one cached sample row.
    Sources,
    /// Open the dashboard agent beside the master (`/rx-dashboard`); without a request it
    /// proposes ideas.
    Edit {
        #[arg(long)]
        model: Option<String>,
        #[arg(long)]
        stdin: bool,
        #[arg(last = true)]
        text: Vec<String>,
    },
    /// Every button design in every state, side by side, to choose `ui.button_style`.
    Demo {
        #[arg(value_parser = ["buttons"])]
        what: String,
        /// No colors, for pasting.
        #[arg(long)]
        plain: bool,
    },
    /// Mark a deploy todo done (the deploy panel's d1–d9).
    #[command(name = "deploy-done", hide = true)]
    DeployDone { id: String },
}

/// The definition files of a project (§18.2), live or staged.
struct Files {
    dir: PathBuf,
    project: String,
}

impl Files {
    fn new(session: &Session) -> Files {
        Files {
            dir: session.config_home.join("rexomp").join("dashboard"),
            project: session.project.clone(),
        }
    }

    fn live(&self) -> Vec<PathBuf> {
        def::files(&self.dir, &self.project)
    }

    fn staging_dir(&self) -> PathBuf {
        self.dir.join(".staging")
    }

    fn staged(&self) -> Vec<PathBuf> {
        def::files(&self.staging_dir(), &self.project)
    }

    /// Staging starts as a copy of the live files.
    fn seed(&self) -> std::io::Result<()> {
        for (live, staged) in self.live().iter().zip(self.staged()) {
            if let Some(parent) = staged.parent() {
                fs::create_dir_all(parent)?;
            }
            match fs::read(live) {
                Ok(bytes) => fs::write(&staged, bytes)?,
                Err(_) => {
                    let _ = fs::remove_file(&staged);
                }
            }
        }
        Ok(())
    }
}

pub(super) fn run(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    command: DashboardCommand,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    let files = Files::new(session);
    let host = |view: &str, slug: Option<String>| DashHost::new(session, ctx, view, slug);
    match command {
        DashboardCommand::Run { view, slug } => {
            let host = host(&view, slug.clone());
            let cache = session
                .dir
                .path()
                .join("cache")
                .join("sources")
                .join(slug.as_deref().unwrap_or(&view));
            let ui = &session.config;
            let idle = match rexomp_config::get(ui.tree(), &["ui", "screensaver", "enabled"])
                .map(|n| &n.value)
            {
                Some(rexomp_config::Value::Boolean(false)) => 0,
                _ => match rexomp_config::get(ui.tree(), &["ui", "screensaver", "idle_minutes"])
                    .map(|n| &n.value)
                {
                    Some(rexomp_config::Value::Integer(n)) => u64::try_from(*n).unwrap_or(10),
                    _ => 10,
                },
            };
            shell::run(
                ShellConfig {
                    view,
                    project: session.project.clone(),
                    files: files.live(),
                    // The whole config dir: definitions, source scripts and config.toml
                    // (`ui.button_style` applies live).
                    watch: vec![session.config_home.join("rexomp")],
                    cache,
                    idle_minutes: idle,
                },
                Arc::new(host),
            )
            .map_err(|e| Failure::new(1, e.to_string()))?;
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Render {
            view,
            slug,
            width,
            height,
            staging,
        } => {
            let paths = if staging {
                files.staged()
            } else {
                files.live()
            };
            let def = Definitions::load(&Definitions::layers(&paths))
                .map_err(|errors| Self_::errors(&errors))?;
            let text = shell::render_text(
                def,
                &view,
                &session.project,
                &host(&view, slug),
                width,
                height,
            );
            print!("{text}");
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Check { live } => {
            let staged = !live && files.staging_dir().is_dir();
            let paths = if staged { files.staged() } else { files.live() };
            let which = if staged { "staged" } else { "live" };
            let def = match Definitions::load(&Definitions::layers(&paths)) {
                Ok(def) => def,
                Err(errors) => {
                    console.out(&format!("{which} definition: {} problem(s)", errors.len()));
                    for error in &errors {
                        console.out(&format!("  {error}"));
                    }
                    return Ok(ExitCode::FAILURE);
                }
            };
            console.out(&format!(
                "{which} definition: valid ({} panels, {} command sources)",
                def.panels.len(),
                def.sources.len()
            ));
            let host = host("master", None);
            let mut failed = false;
            for (id, source) in &def.sources {
                match CommandRunner::run(source, &host) {
                    Ok(data) => console.out(&format!(
                        "  source {id}: ok, {} items{}",
                        data.items.len(),
                        Self_::sample(&data)
                    )),
                    Err(error) => {
                        failed = true;
                        console.out(&format!("  source {id}: FAILED: {error}"));
                    }
                }
            }
            for width in [80, 130, 200] {
                console.out(&format!("\n--- master view at {width} columns ---"));
                let text =
                    shell::render_text(def.clone(), "master", &session.project, &host, width, 24);
                console.out(text.trim_end());
            }
            Ok(if failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            })
        }
        DashboardCommand::Apply => {
            let staged = files.staged();
            if !files.staging_dir().is_dir() {
                return Err(Failure::new(
                    1,
                    "nothing staged: `rexomp-next dashboard edit` starts a staged copy",
                ));
            }
            let def = Definitions::load(&Definitions::layers(&staged))
                .map_err(|errors| Self_::errors(&errors))?;
            let host = host("master", None);
            for (id, source) in &def.sources {
                CommandRunner::run(source, &host).map_err(|e| {
                    Failure::new(
                        1,
                        format!("source {id} fails its dry run: {e}; not applied"),
                    )
                })?;
            }
            let mut changed = Vec::new();
            for (live, staged) in files.live().iter().zip(&staged) {
                let file = Versioned::new(live);
                let now = file.read().map_err(|e| Failure::new(1, e.to_string()))?;
                let next = fs::read_to_string(staged).ok();
                if now == next {
                    continue;
                }
                match &next {
                    Some(text) => file.write(text, false),
                    None => file.remove().map(drop),
                }
                .map_err(|e| Failure::new(1, e.to_string()))?;
                changed.push(live.display().to_string());
            }
            if changed.is_empty() {
                console.out("nothing to apply: the staged definition is the live one");
            } else {
                console.out(&format!(
                    "applied {} (previous version kept; `rexomp-next dashboard undo` restores it)",
                    changed.join(", ")
                ));
            }
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Undo => {
            let newest = files
                .live()
                .into_iter()
                .filter_map(|path| {
                    let file = Versioned::new(&path);
                    let at = file.history().ok()?.first()?.at;
                    Some((at, file))
                })
                .max_by_key(|(at, _)| *at);
            let Some((_, file)) = newest else {
                return Err(Failure::new(1, "nothing to undo"));
            };
            file.undo().map_err(|e| Failure::new(1, e.to_string()))?;
            files.seed().map_err(|e| Failure::new(1, e.to_string()))?;
            console.out(&format!("restored the previous {}", file.file().display()));
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::History => {
            for path in files.live() {
                let versions = Versioned::new(&path)
                    .history()
                    .map_err(|e| Failure::new(1, e.to_string()))?;
                console.out(&format!(
                    "{}: {} previous version(s)",
                    path.display(),
                    versions.len()
                ));
                for version in versions {
                    console.out(&format!(
                        "  {}  {}",
                        version.at,
                        if version.absent { "no file" } else { "file" }
                    ));
                }
            }
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Diff => {
            for path in files.live() {
                let file = Versioned::new(&path);
                let Some(previous) = file.history().ok().and_then(|h| h.into_iter().next()) else {
                    continue;
                };
                let before = if previous.absent {
                    String::new()
                } else {
                    fs::read_to_string(&previous.path).unwrap_or_default()
                };
                let after = file.read().ok().flatten().unwrap_or_default();
                let patch = diffy::create_patch(&before, &after);
                console.out(&format!(
                    "@@ {} @@\n{}",
                    path.display(),
                    patch
                        .to_string()
                        .lines()
                        .skip(2)
                        .collect::<Vec<_>>()
                        .join("\n")
                ));
            }
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Gap { text } => {
            let file = files.dir.join("gaps.md");
            fs::create_dir_all(&files.dir).map_err(|e| Failure::new(1, e.to_string()))?;
            let mut gaps = fs::read_to_string(&file).unwrap_or_else(|_| "# Dashboard gaps\n\nRequests the dashboard could not express; turn them into rexomp feature requests.\n\n".to_owned());
            gaps.push_str(&format!("- {} {}\n", ctx.today(), text.join(" ")));
            fs::write(&file, gaps).map_err(|e| Failure::new(1, e.to_string()))?;
            console.out(&format!("recorded in {}", file.display()));
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Schema => {
            console.out(&Self_::schema());
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Sources => {
            console.out(&Self_::sources(session, &files));
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Edit { model, stdin, text } => {
            files.seed().map_err(|e| Failure::new(1, e.to_string()))?;
            let text = if stdin {
                let mut text = String::new();
                std::io::stdin()
                    .read_to_string(&mut text)
                    .map_err(|e| Failure::new(1, e.to_string()))?;
                text
            } else {
                text.join(" ")
            };
            MasterCli::dashboard(ctx, model.as_deref(), &text, console)
        }
        DashboardCommand::Demo { what: _, plain } => {
            use std::io::IsTerminal;
            let (look, warning) = host("master", None).look();
            if let Some(warning) = warning {
                console.out(&format!("warning: {warning}"));
            }
            console.out(&format!(
                "ui.button_style = \"{}\", ui.icons = {}; change it with `rexomp-next config set ui.button_style <name>`",
                look.style.name(),
                look.icons
            ));
            let color = !plain && std::io::stdout().is_terminal();
            for icons in [true, false] {
                let buf = button::demo(icons, Some(look.style));
                let text = if color {
                    rexomp_tui::text::ansi(&buf)
                } else {
                    rexomp_tui::text::plain(&buf)
                };
                console.out(text.trim_end());
            }
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::DeployDone { id } => {
            let path = session.dir.path().join("deploy-done.json");
            let mut done: Vec<String> = fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .unwrap_or_default();
            if !done.contains(&id) {
                done.push(id);
            }
            fs::write(&path, serde_json::to_string(&done).unwrap_or_default())
                .map_err(|e| Failure::new(1, e.to_string()))?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// Helpers that format for the agent and the CLI.
struct Self_;

impl Self_ {
    fn errors(errors: &[def::DefError]) -> Failure {
        Failure::new(
            1,
            errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    fn sample(data: &SourceData) -> String {
        data.items
            .first()
            .map(|row| format!(", first: {}", Value::Object(row.clone())))
            .unwrap_or_default()
    }

    /// The catalog the dashboard agent works from (§18.6).
    fn schema() -> String {
        format!(
            "Dashboard definition, version 1 (TOML). Files: ~/.config/rexomp/dashboard/dashboard.toml (global) and \
dashboard/projects/<project>.toml; they merge over the built-in default by id; `remove = true` deletes a panel or \
source; a view's `layouts` replace the default's whole. Scripts for command sources go in ~/.config/rexomp/sources/.\n\n\
[views.master|worker] header = {{ left, right }} templates; [[views.<v>.layouts]] when = \"<expr over width, height>\", \
root = {{ row|col = [panel ids or nested {{ row|col = …, size }}] }}; size = \"fill\" | N columns | {{ pct, min, max, fit = \"width - need\" }}.\n\n\
[panels.<id>] title, widget, source, filter (expr), sort = [{{field, order = asc|desc}}], height = {{ min, max = N|\"rows\"|\"rows+N\", priority }}, \
number_rows, row_keys = digits|d|none, row_action, keys = {{ <key> = action }}, empty, hide_when = empty|source_missing|never|<expr>, \
overflow, header, footer (templates), group_by + groups, buttons = [{{ key, label, action, target, text, command, pane, confirm, when }}].\n\
Widgets: {widgets}.\n  table: columns = [{{ field, format, style, flex, max = N|\"content\", min, width, protect, drop, hide_below, align = left|right, icons }}]\n  \
list: line = \"<template per item>\", style\n  kv: items {{key, value, format?}} or meta\n  meter: items {{label, pct, resets_at?, text?}}\n  \
sparkline: field, window\n  text: source text (markdown: # headings, - lists, `code`)\n  log: items {{line}}, window, highlight\n  badges: items {{label}}, style\n  buttons: buttons only\n\n\
Templates: {{path}}, {{path|format}}, {{flag|text if set}}, {{flag|then|else}}, {{meta.x}}, {{source:<id>|count}}, {{source:<id>/meta.x}}, {{project}}, {{now|time}}, \
{{fetched_at|ago}}, {{stale| · stale}}, {{refreshing|…}}.\nFormats: {formats}, trunc:N, join:SEP, \"#{{}}\" patterns.\nStyles: {styles}; \
style = \"bold green\" or {{ by = \"<field>\", map = {{ value = \"style\" }}, default }}.\n\
Expressions: comparisons, &&, ||, !, in [..], + -, field paths (row fields, meta.x, width, height, need).\n\
Actions: {actions}. jump target \"{{worker}}\"; open_url target; run command = [argv] (pane = true for a service pane); \
send_to_master text; send_to_agent target (a block) + text; copy text; confirm = \"question\".\n\n\
[sources.<id>] command = [argv] (no shell unless `sh -c`), cwd = root|worktree|config, every = \"2m\", timeout = \"10s\" (max 60 s), \
env = [allowed vars], shape = records|meters|text|lines. The command prints JSON: {{\"items\": [..], \"meta\": {{..}}}}, a bare array, \
or {{\"text\": \"..\"}}; it gets REXOMP_PROJECT, REXOMP_ROOT_PATH and REXOMP_STATE. Exit ≠ 0 or bad JSON → the panel keeps its last \
data, marked stale.\n\nBuilt-in sources: {builtins}.",
            widgets = def::WIDGETS.join(", "),
            formats = rexomp_tui::format::Format::NAMES.join(", "),
            styles = rexomp_tui::theme::Theme::TOKENS.join(", "),
            actions = def::ACTIONS.join(", "),
            builtins = BUILTINS
                .iter()
                .map(|b| format!("builtin:{b}"))
                .collect::<Vec<_>>()
                .join(", "),
        )
    }

    fn sources(session: &Session, files: &Files) -> String {
        let cache = session.dir.path().join("cache").join("sources");
        let def = Definitions::load(&Definitions::layers(&files.live())).ok();
        let ids: Vec<String> = BUILTINS
            .iter()
            .map(|b| format!("builtin:{b}"))
            .chain(
                def.iter()
                    .flat_map(|d| d.sources.keys().map(|k| format!("command:{k}"))),
            )
            .collect();
        let mut out = String::new();
        for id in ids {
            let sample = ["master", "worker"]
                .iter()
                .find_map(|view| {
                    fs::read_to_string(
                        cache
                            .join(view)
                            .join(format!("{}.json", id.replace([':', '/'], "_"))),
                    )
                    .ok()
                })
                .and_then(|text| serde_json::from_str::<SourceData>(&text).ok())
                .map(|data| {
                    let meta = if data.meta.is_empty() {
                        String::new()
                    } else {
                        format!(" meta {}", Value::Object(data.meta.clone()))
                    };
                    format!("{}{}", Self::sample(&data).trim_start_matches(", "), meta)
                })
                .unwrap_or_else(|| "(no cached sample yet)".to_owned());
            out.push_str(&format!("{id}: {}\n", rexomp_tui::text::cut(&sample, 400)));
        }
        out
    }

    /// The prompt's appendix for the dashboard agent: catalog, sources and current files.
    fn agent_context(session: &Session) -> String {
        let files = Files::new(session);
        let mut out = format!(
            "\n## Schema\n\n{}\n\n## Sources (one cached sample each)\n\n{}\n## Staged files (edit these)\n",
            Self::schema(),
            Self::sources(session, &files)
        );
        for path in files.staged() {
            let text =
                fs::read_to_string(&path).unwrap_or_else(|_| "(does not exist yet)".to_owned());
            out.push_str(&format!("\n### {}\n```toml\n{text}\n```\n", path.display()));
        }
        out.push_str(&format!(
            "\n## Built-in default (read only; override by id)\n```toml\n{}\n```\n",
            def::DEFAULT
        ));
        out
    }
}

pub(super) fn agent_context(session: &Session) -> String {
    Self_::agent_context(session)
}

/// Built-in sources and action effects for a band.
struct DashHost {
    dir: StateDir,
    root: PathBuf,
    project: String,
    config_dir: PathBuf,
    bin: PathBuf,
    view: String,
    slug: Option<String>,
    /// The agent block the band belongs to, where its panes anchor.
    anchor: Option<String>,
    gh: GhCli,
    rex: RexCli,
    git_deadline: Duration,
    omp_deadline: Duration,
    /// Keeps the last good config file when an edit breaks it.
    loader: std::sync::Mutex<rexomp_config::Loader>,
}

impl DashHost {
    fn new(
        session: &Session,
        ctx: &rexomp_client::lifecycle::Ctx<'_>,
        view: &str,
        slug: Option<String>,
    ) -> DashHost {
        let timeouts = session.config.timeouts();
        DashHost {
            dir: session.dir.clone(),
            root: session.root.clone(),
            project: session.project.clone(),
            config_dir: session.config_home.join("rexomp"),
            bin: ctx.env.bin.clone(),
            view: view.to_owned(),
            slug,
            anchor: std::env::var("REXOMP_ANCHOR_BLOCK")
                .ok()
                .or_else(|| ctx.env.rex_block.clone()),
            gh: GhCli::new(timeouts.gh),
            rex: RexCli::new(timeouts.rex),
            git_deadline: timeouts.git,
            omp_deadline: Duration::from_secs(30),
            loader: std::sync::Mutex::new(rexomp_config::Loader::default()),
        }
    }

    /// Actions run in the worker's worktree from a Work pane, in the project root otherwise.
    fn run_cwd(&self) -> PathBuf {
        self.cwd(if self.slug.is_some() {
            "worktree"
        } else {
            "root"
        })
    }

    fn state(&self) -> Result<State, String> {
        Overlay::read(&self.dir, &Kit)
            .map(|o| o.state)
            .map_err(|e| e.to_string())
    }

    fn worker(&self) -> Result<Worker, String> {
        let slug = self
            .slug
            .as_deref()
            .ok_or("no worker: run the Work pane with --slug")?;
        self.state()?
            .workers
            .into_iter()
            .find(|w| w.slug == slug)
            .ok_or_else(|| format!("no worker {slug}"))
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> Result<String, String> {
        let out = System
            .run(&Cmd::new("git", self.git_deadline).cwd(cwd).args(args))
            .map_err(|e| e.to_string())?;
        if out.success() {
            Ok(out.stdout)
        } else {
            Err(out.stderr.trim().to_owned())
        }
    }

    fn records(items: Vec<Value>) -> SourceData {
        SourceData {
            items: items
                .into_iter()
                .filter_map(|v| v.as_object().cloned())
                .collect(),
            ..SourceData::default()
        }
    }

    fn meta(meta: Value) -> SourceData {
        SourceData {
            meta: meta.as_object().cloned().unwrap_or_default(),
            ..SourceData::default()
        }
    }

    fn prs(&self) -> std::collections::BTreeMap<String, String> {
        let (prs, age) = rexomp_client::lifecycle::ls::PrCache::read(&self.dir);
        if age.is_none_or(|age| age > rexomp_client::lifecycle::ls::PrCache::MAX_AGE_MS) {
            let _ = Detached::spawn(
                &self.bin,
                ["_pr-refresh"],
                &[("REXOMP_STATE", self.dir.path().as_os_str())],
                &self.root,
                &self.dir.logs().join("pr-refresh.log"),
            );
        }
        prs
    }

    /// `#12 OPEN` from the PR cache → `OPEN`.
    fn pr_state(prs: &std::collections::BTreeMap<String, String>, branch: &str) -> Value {
        prs.get(branch)
            .and_then(|s| s.split_whitespace().nth(1))
            .map_or(Value::Null, |s| Value::String(s.to_owned()))
    }

    fn workers_active(&self) -> Result<SourceData, String> {
        let state = self.state()?;
        let prs = self.prs();
        let status = Core::agent_status(&self.dir).unwrap_or(Value::Null);
        let now = SystemClock.millis();
        let items = state
            .workers
            .iter()
            .filter(|w| w.status != WorkerStatus::Wrapped)
            .map(|w| {
                let block = w.block.clone().unwrap_or_default();
                let report = &status["reports"][&block];
                let rex = status["statuses"][&block]["record"]["state"].as_str().unwrap_or_default().to_owned();
                let init = InitFiles::at(self.dir.path(), &w.slug);
                // An init dir without a log is a project without an init script.
                let init_state = if !init.log().exists() {
                    None
                } else {
                    match init.exit() {
                        None => Some("init"),
                        Some(0) => None,
                        Some(_) => Some("init_failed"),
                    }
                };
                let agent = report["state"].as_str().unwrap_or_default();
                let waiting = agent == "waiting" || rex == "blocked" || rex == "question";
                let removing = w.wrap.is_some();
                let closed = w.tab.as_deref() == Some("closed") || w.block.is_none();
                let status = if removing {
                    "removing"
                } else if let Some(init) = init_state {
                    init
                } else if waiting {
                    "waiting"
                } else if agent == "working" || rex == "working" {
                    "working"
                } else {
                    "idle"
                };
                // rexomp 0.15's groups: Working, Waiting, Finished, Open, No tab, Removing.
                let group = if removing {
                    "Removing"
                } else if closed {
                    "No tab"
                } else if status == "waiting" {
                    "Waiting"
                } else if status == "working" || status == "init" {
                    "Working"
                } else if agent == "idle" {
                    "Finished"
                } else {
                    "Open"
                };
                let activity = if status == "waiting" {
                    "Waits for your answer".to_owned()
                } else {
                    report["activity"].as_str().filter(|a| !a.is_empty()).unwrap_or(if agent == "idle" { "Idle" } else { "" }).to_owned()
                };
                json!({
                    "slug": w.slug, "name": Self::name(w), "type": w.kind, "title": w.title, "branch": w.branch,
                    "status": status, "group": group, "dot": "●",
                    "pr_state": Self::pr_state(&prs, &w.branch),
                    "tab": if closed { "closed" } else { "open" },
                    "age": now.saturating_sub(w.created_at) / 1000,
                    "model": w.model.clone().or_else(|| {
                        report["transcript"].as_str().or(w.omp_session_file.as_deref()).and_then(Self::transcript_model)
                    }),
                    "activity": activity,
                    "worker": format!("{}|{}", w.rex_session.clone().unwrap_or_default(), w.window.clone().unwrap_or_default()),
                    "block": block,
                    "created_at": w.created_at,
                })
            })
            .collect();
        Ok(Self::records(items))
    }

    fn workers_done(&self) -> Result<SourceData, String> {
        let state = self.state()?;
        let prs = self.prs();
        let monday = Self::week_start();
        let items = state
            .workers
            .iter()
            .filter(|w| w.status == WorkerStatus::Wrapped && w.wrapped_at.is_some_and(|at| at >= monday))
            .map(|w| {
                let wrapped = w.wrapped_at.unwrap_or(w.created_at);
                json!({
                    "slug": w.slug, "name": Self::name(w), "type": w.kind, "title": w.title, "branch": w.branch,
                    "status": "wrapped", "dot": "●", "pr_state": Self::pr_state(&prs, &w.branch),
                    // Wrap closes the tab.
                    "tab": "closed",
                    "result": w.result.clone(),
                    "age": wrapped.saturating_sub(w.created_at) / 1000,
                    "model": w.model.clone().or_else(|| w.omp_session_file.as_deref().and_then(Self::transcript_model)),
                    "wrapped_at": wrapped,
                    "worker": format!("{}|{}", w.rex_session.clone().unwrap_or_default(), w.window.clone().unwrap_or_default()),
                })
            })
            .collect();
        Ok(Self::records(items))
    }

    /// The model of the last assistant message (else the last `model_change`) in the tail of the
    /// agent's transcript, as eclips reads it.
    fn transcript_model(path: &str) -> Option<String> {
        use std::io::{Seek, SeekFrom};
        const TAIL: u64 = 256 * 1024;
        let mut file = fs::File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(TAIL))).ok()?;
        let mut tail = Vec::new();
        file.take(TAIL).read_to_end(&mut tail).ok()?;
        let tail = String::from_utf8_lossy(&tail);
        let mut change = None;
        for line in tail.lines().rev() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if entry["message"]["role"] == "assistant"
                && let Some(model) = entry["message"]["model"].as_str()
            {
                return Some(model.to_owned());
            }
            if change.is_none() && entry["type"] == "model_change" {
                change = entry["model"].as_str().map(str::to_owned);
            }
        }
        change
    }

    /// eclips' row name: `[Type] Title`, else the slug.
    fn name(worker: &Worker) -> String {
        if worker.kind.is_empty() {
            worker.slug.clone()
        } else {
            format!("[{}] {}", worker.kind, worker.title)
        }
    }

    /// Monday 00:00 local, in Unix milliseconds.
    fn week_start() -> u64 {
        let now = jiff::ZonedDateTime::now();
        let days = i64::from(now.weekday().to_monday_zero_offset());
        now.start_of_day()
            .ok()
            .and_then(|start| start.checked_sub(jiff::Span::new().days(days)).ok())
            .map_or(0, |monday| {
                u64::try_from(monday.timestamp().as_millisecond()).unwrap_or(0)
            })
    }

    /// `omp usage --json -p anthropic` as eclips' meters.
    fn usage(&self) -> Result<SourceData, String> {
        let out = System
            .run(&Cmd::new("omp", self.omp_deadline).args(["usage", "--json", "-p", "anthropic"]))
            .map_err(|e| e.to_string())?;
        if !out.success() {
            return Err(format!("omp usage: {}", out.stderr.trim()));
        }
        let value: Value =
            serde_json::from_str(&out.stdout).map_err(|e| format!("omp usage: {e}"))?;
        let report = value["reports"]
            .as_array()
            .and_then(|r| r.first())
            .cloned()
            .unwrap_or(Value::Null);
        let meta = &report["metadata"];
        let email = meta["email"].as_str().unwrap_or_default();
        let short: String = email.chars().take(2).collect();
        let plan = meta["subscriptionPlan"].as_str().unwrap_or_default();
        let resets = report["resetCredits"]["availableCount"]
            .as_u64()
            .unwrap_or(0);
        let mut account = format!("{short}… · {plan}");
        if resets > 0 {
            account.push_str(&format!(
                " · {resets} reset{} available",
                if resets == 1 { "" } else { "s" }
            ));
        }
        let limits = report["limits"].as_array().cloned().unwrap_or_default();
        let items = limits
            .iter()
            .map(|limit| {
                let label = limit["label"].as_str().unwrap_or_default();
                let label = match label {
                    "Claude 5 Hour" => "Session 5h".to_owned(),
                    "Claude 7 Day" => "Week all".to_owned(),
                    other => match other
                        .strip_prefix("Claude 7 Day (")
                        .and_then(|l| l.strip_suffix(')'))
                    {
                        Some(model) => format!("Week {model}"),
                        None => other.strip_prefix("Claude ").unwrap_or(other).to_owned(),
                    },
                };
                // Seconds or milliseconds, depending on the omp version.
                let resets_at = limit["window"]["resetsAt"].as_f64().map(|t| {
                    if t < 1e12 {
                        (t * 1000.0) as u64
                    } else {
                        t as u64
                    }
                });
                let pct = limit["amount"]["usedFraction"]
                    .as_f64()
                    .map_or(0.0, |f| f * 100.0);
                json!({ "label": label, "pct": pct, "resets_at": resets_at })
            })
            .collect();
        let mut data = Self::records(items);
        data.meta
            .insert("account".to_owned(), Value::String(account));
        Ok(data)
    }

    /// The project's `deploy.sh` (eclips contract) as the deploy panel's lines.
    fn deploy(&self) -> Result<SourceData, String> {
        let sources = rexomp_config::Sources {
            config_home: self
                .config_dir
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default(),
            home: std::env::home_dir(),
            project: Some(rexomp_config::Project {
                root: self.root.clone(),
                name: self.project.clone(),
            }),
            env: Vec::new(),
        };
        let scripts = ProjectScripts::new(&sources).ok_or("no project")?;
        let script = scripts.file(ScriptName::Deploy).file().to_path_buf();
        if !script.is_file() {
            // `source_missing`: the panel hides.
            return Err("no deploy.sh".to_owned());
        }
        let out = System
            .run(
                &Cmd::new(&script, DEPLOY_TIMEOUT)
                    .cwd(&self.root)
                    .env("REXOMP_ROOT_PATH", &self.root)
                    .env("ECLIPS_ROOT_PATH", &self.root)
                    .env("REXOMP_PROJECT", &self.project),
            )
            .map_err(|e| e.to_string())?;
        if !out.success() {
            return Err(format!("deploy.sh exited with {}", out.code));
        }
        let problems = rexomp_client::setup::DeployContract::check(&out.stdout);
        if !problems.is_empty() {
            return Err(format!("deploy.sh: {}", problems.join("; ")));
        }
        let value: Value = serde_json::from_str(&out.stdout).map_err(|e| e.to_string())?;
        let done: Vec<String> = fs::read_to_string(self.dir.path().join("deploy-done.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let mut items = Vec::new();
        let line = |kind: &str, prefix: &str, text: String, todo: Option<&str>| json!({"kind": kind, "prefix": prefix, "text": text, "todo_id": todo});
        items.push(line("section", " ", "ships next deploy".to_owned(), None));
        let pending = value["pending"].as_array().cloned().unwrap_or_default();
        if pending.is_empty() {
            items.push(line("empty", "   ", "nothing pending".to_owned(), None));
        }
        for pr in &pending {
            let ci = pr["ci"].as_str().unwrap_or("unknown");
            let mark = match ci {
                "ok" => " ✓ ",
                "running" => " ◐ ",
                "failed" => " ✗ ",
                _ => " – ",
            };
            items.push(line(
                ci,
                mark,
                format!("#{} {}", pr["pr"], pr["title"].as_str().unwrap_or_default()),
                None,
            ));
            for todo in pr["todos"].as_array().cloned().unwrap_or_default() {
                items.push(line(
                    "todo",
                    "     · ",
                    todo["text"].as_str().unwrap_or_default().to_owned(),
                    None,
                ));
            }
        }
        items.push(line("section", " ", "after deploy".to_owned(), None));
        let mut any = false;
        for pr in value["deployed"].as_array().cloned().unwrap_or_default() {
            for todo in pr["todos"].as_array().cloned().unwrap_or_default() {
                let id = todo["id"].as_str().unwrap_or_default();
                if done.iter().any(|d| d == id) {
                    continue;
                }
                any = true;
                items.push(line(
                    "done_key",
                    "",
                    format!(
                        "#{} {}",
                        pr["pr"],
                        todo["text"].as_str().unwrap_or_default()
                    ),
                    Some(id),
                ));
            }
        }
        if !any {
            items.push(line("empty", "   ", "nothing to do".to_owned(), None));
        }
        let deployed_ms = value["prod"]["deployedAt"]
            .as_str()
            .and_then(|s| s.parse::<jiff::Timestamp>().ok())
            .map(|ts| ts.as_millisecond());
        let base = self
            .git(&self.root, &["rev-parse", "--abbrev-ref", "origin/HEAD"])
            .unwrap_or_default();
        let mut data = Self::records(items);
        data.meta = value.as_object().cloned().unwrap_or_default();
        data.meta.insert(
            "deployed_ago".to_owned(),
            Value::String(deployed_ms.map_or_else(String::new, |ms| {
                rexomp_tui::format::Format::duration(
                    SystemClock
                        .millis()
                        .saturating_sub(u64::try_from(ms).unwrap_or(0))
                        / 1000,
                )
            })),
        );
        data.meta.insert(
            "base".to_owned(),
            Value::String(base.trim().trim_start_matches("origin/").to_owned()),
        );
        Ok(data)
    }

    fn worker_task(&self) -> Result<SourceData, String> {
        let worker = self.worker()?;
        let state = self.state()?;
        let brief = state
            .memory
            .get(&format!("briefs/{}.md", worker.slug))
            .cloned()
            .unwrap_or_default();
        let text = brief
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(6)
            .collect::<Vec<_>>()
            .join("\n");
        let mut data = Self::meta(json!({
            "kind": format!("[{}]", worker.kind), "title": worker.title, "branch": worker.branch,
            "slug": worker.slug, "block": worker.block, "worktree": worker.worktree,
        }));
        data.text = Some(text);
        Ok(data)
    }

    /// The agent's `todo` tool details (OQ-9): every object with `content`, under any list.
    fn todo(&self) -> Result<SourceData, String> {
        let worker = self.worker()?;
        let block = worker.block.unwrap_or_default();
        let status = Core::agent_status(&self.dir).ok_or("core offline")?;
        let todo = &status["reports"][&block]["todo"];
        let mut items = Vec::new();
        Self::tasks(todo, None, &mut items);
        Ok(Self::records(items))
    }

    fn tasks(value: &Value, list: Option<&str>, out: &mut Vec<Value>) {
        match value {
            Value::Array(items) => items.iter().for_each(|item| Self::tasks(item, list, out)),
            Value::Object(map) if map.contains_key("content") => {
                let status = map
                    .get("status")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| list.map(|l| l.trim_end_matches("Tasks").to_owned()))
                    .unwrap_or_else(|| "pending".to_owned());
                let mark = match status.as_str() {
                    "completed" => "✓",
                    "in_progress" | "current" => "◐",
                    "abandoned" => "✗",
                    _ => "○",
                };
                out.push(json!({"content": map["content"], "status": status, "mark": mark}));
            }
            Value::Object(map) => map
                .iter()
                .for_each(|(key, item)| Self::tasks(item, Some(key), out)),
            _ => {}
        }
    }

    fn git_status(&self) -> Result<SourceData, String> {
        let worker = self.worker()?;
        let out = self.git(Path::new(&worker.worktree), &["status", "--porcelain=v1"])?;
        let items = out
            .lines()
            .take(50)
            .map(|line| json!({"code": line.get(..2).unwrap_or("").trim(), "path": line.get(3..).unwrap_or("")}))
            .collect();
        Ok(Self::records(items))
    }

    fn git_commits(&self) -> Result<SourceData, String> {
        let worker = self.worker()?;
        let range = format!("{}..HEAD", worker.base);
        let out = self.git(
            Path::new(&worker.worktree),
            &["log", "--format=%h%x09%s", "-n", "30", &range],
        )?;
        let items = out
            .lines()
            .map(|line| {
                let (sha, subject) = line.split_once('\t').unwrap_or((line, ""));
                json!({"sha": sha, "subject": subject})
            })
            .collect();
        Ok(Self::records(items))
    }

    fn worker_pr(&self) -> Result<SourceData, String> {
        let worker = self.worker()?;
        let pr = self
            .gh
            .pr_for_branch(&self.root, &worker.branch)
            .map_err(|e| e.to_string())?;
        Ok(Self::meta(match pr {
            Some(pr) => {
                let state = match pr.state {
                    PrState::Open => "open",
                    PrState::Merged => "merged",
                    PrState::Closed => "closed",
                };
                json!({"checked": true, "number": pr.number, "state": state, "url": pr.url, "title": pr.title, "badge": format!("#{} {state}", pr.number)})
            }
            None => json!({"checked": true, "badge": "no PR"}),
        }))
    }

    /// Zed's `.zed/tasks.json` (JSON with comments): label and the shell line, pinned 1–9.
    fn tasks_file(&self) -> Result<SourceData, String> {
        let worker = self.worker()?;
        let path = Path::new(&worker.worktree).join(".zed").join("tasks.json");
        let Ok(text) = fs::read_to_string(&path) else {
            return Ok(SourceData::default());
        };
        let json: String = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        let tasks: Vec<Value> =
            serde_json::from_str(&json).map_err(|e| format!("{}: {e}", path.display()))?;
        let items = tasks
            .iter()
            .filter_map(|task| {
                let label = task["label"].as_str()?;
                let mut command = task["command"].as_str()?.to_owned();
                for arg in task["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    command.push(' ');
                    command.push_str(arg);
                }
                Some(json!({"label": label, "command": command}))
            })
            .collect();
        Ok(Self::records(items))
    }

    fn memory(&self, id: &str) -> Result<SourceData, String> {
        let state = self.state()?;
        match id {
            "memory.open_questions" => Ok(SourceData {
                text: Some(
                    state
                        .memory
                        .get("open-questions.md")
                        .cloned()
                        .unwrap_or_default(),
                ),
                ..SourceData::default()
            }),
            "memory.recent" => {
                let since = std::time::SystemTime::now() - Duration::from_secs(7 * 86_400);
                let dir = self.dir.memory();
                let items = state
                    .memory
                    .iter()
                    .filter(|(path, _)| fs::metadata(dir.join(path)).and_then(|m| m.modified()).is_ok_and(|t| t >= since))
                    .map(|(path, content)| json!({"path": path, "title": content.lines().next().unwrap_or_default().trim_start_matches("# ")}))
                    .collect();
                Ok(Self::records(items))
            }
            _ => {
                let items = state
                    .memory
                    .iter()
                    .map(|(path, content)| json!({"path": path, "title": content.lines().next().unwrap_or_default().trim_start_matches("# ")}))
                    .collect();
                Ok(Self::records(items))
            }
        }
    }
}

impl Host for DashHost {
    fn builtin(&self, id: &str) -> Result<SourceData, String> {
        match id {
            "workers.active" => self.workers_active(),
            "workers.done_week" => self.workers_done(),
            "usage.claude" => self.usage(),
            "scripts.deploy" => self.deploy(),
            "prs" => {
                let prs = self.prs();
                let open = prs.values().filter(|s| s.ends_with("OPEN")).count();
                let items = prs
                    .iter()
                    .map(|(branch, pr)| json!({"branch": branch, "pr": pr}))
                    .collect();
                let mut data = Self::records(items);
                data.meta.insert("open".to_owned(), Value::from(open));
                Ok(data)
            }
            "memory.index" | "memory.open_questions" | "memory.recent" => self.memory(id),
            "inbox.pending" => {
                let items = Inbox::pending(&self.dir)
                    .map_err(|e| e.to_string())?
                    .into_iter()
                    .filter_map(|id| {
                        fs::read_to_string(self.dir.inbox_new().join(format!("{id}.json"))).ok()
                    })
                    .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
                    .collect();
                Ok(Self::records(items))
            }
            "core.health" => {
                let health = CoreHealth::read(&self.dir);
                Ok(Self::meta(
                    json!({"online": health.live.is_some(), "pending": health.pending, "banner": health.banner()}),
                ))
            }
            "masters" => {
                let items = self.state()?.masters.iter().map(|m| json!({"id": m.id, "window": m.window, "last_active_at": m.last_active_at})).collect();
                Ok(Self::records(items))
            }
            "sync_main" => {
                let value: Value = fs::read_to_string(self.dir.path().join("sync-main.json"))
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .unwrap_or(Value::Null);
                if value.is_null() {
                    return Ok(SourceData::default());
                }
                let at = rexomp_tui::format::Format::apply("hm", &value["at"], 0);
                let short = |v: &Value| {
                    v.as_str()
                        .map(|s| s[..s.len().min(7)].to_owned())
                        .unwrap_or_default()
                };
                let line = match value["result"].as_str() {
                    Some("ok") | Some("updated") => format!(
                        "[main ↻ {at} ✓ {}→{}]",
                        short(&value["old"]),
                        short(&value["new"])
                    ),
                    Some(result) => format!(
                        "[main ↻ {at} {result}: {}]",
                        value["reason"].as_str().unwrap_or_default()
                    ),
                    None => String::new(),
                };
                let mut data = Self::meta(value);
                data.meta.insert("line".to_owned(), Value::String(line));
                Ok(data)
            }
            "worker.task" => self.worker_task(),
            "agent.todo" => self.todo(),
            "git.status" => self.git_status(),
            "git.commits" => self.git_commits(),
            "worker.pr" => self.worker_pr(),
            "worker.tasks" => self.tasks_file(),
            other => Err(format!("unknown built-in source {other}")),
        }
    }

    fn every(&self, id: &str) -> Duration {
        match id {
            "usage.claude" | "scripts.deploy" => SLOW,
            "prs" | "worker.pr" => Duration::from_secs(60),
            "workers.active" | "workers.done_week" | "agent.todo" | "core.health" => {
                Duration::from_secs(2)
            }
            "git.status" | "git.commits" => Duration::from_secs(3),
            _ => Duration::from_secs(10),
        }
    }

    fn request(&self, request: &Request) -> Result<Option<String>, String> {
        match request {
            Request::Jump(target) => {
                let (session, window) = target.split_once('|').ok_or("this row has no tab")?;
                if window.is_empty() {
                    return Err("this worker has no tab: /rx-respawn it".to_owned());
                }
                let apps = self.rex.apps().map_err(|e| e.to_string())?;
                let app = apps.first().ok_or("no Rex app is connected")?;
                self.rex
                    .select(&app.client_id, session, window)
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
            Request::OpenUrl(url) => {
                if url.is_empty() {
                    return Err("no URL".to_owned());
                }
                let opener = if cfg!(target_os = "macos") {
                    "open"
                } else {
                    "xdg-open"
                };
                System
                    .run(&Cmd::new(opener, Duration::from_secs(5)).arg(url))
                    .map_err(|e| e.to_string())?;
                Ok(None)
            }
            Request::Run { argv, pane } => {
                let (program, args) = argv.split_first().ok_or("empty command")?;
                let program = if program == "rexomp-next" {
                    self.bin.display().to_string()
                } else {
                    program.clone()
                };
                if *pane {
                    let mut pane_args = vec![
                        "pane".to_owned(),
                        "open".to_owned(),
                        "--kind".to_owned(),
                        "service".to_owned(),
                        "--label".to_owned(),
                        argv.join(" "),
                        "--".to_owned(),
                        program,
                    ];
                    pane_args.extend(args.iter().cloned());
                    let mut cmd = Cmd::new(&self.bin, Duration::from_secs(10))
                        .args(pane_args)
                        .cwd(self.run_cwd());
                    if let Some(anchor) = &self.anchor {
                        cmd = cmd.env("REXOMP_ANCHOR_BLOCK", anchor);
                    }
                    let out = System.run(&cmd).map_err(|e| e.to_string())?;
                    return if out.success() {
                        Ok(None)
                    } else {
                        Err(out.stderr.trim().to_owned())
                    };
                }
                let out = System
                    .run(
                        &Cmd::new(&program, Duration::from_secs(30))
                            .args(args)
                            .cwd(self.run_cwd()),
                    )
                    .map_err(|e| e.to_string())?;
                let first = |text: &str| text.lines().next().unwrap_or_default().to_owned();
                if out.success() {
                    Ok(Some(first(&out.stdout)).filter(|t| !t.is_empty()))
                } else {
                    Err(first(&out.stderr))
                }
            }
            Request::SendToMaster(text) => {
                let message = InboxMessage {
                    id: OpId::next(SystemClock.millis(), fastrand::u128(..), None).to_string(),
                    kind: MessageKind::Plugin,
                    from: format!("dashboard:{}", self.view),
                    text: text.clone(),
                    reference: None,
                };
                Inbox::post(&self.dir, &message).map_err(|e| e.to_string())?;
                Ok(Some("sent to the master".to_owned()))
            }
            Request::SendToAgent { block, text } => {
                if block.is_empty() {
                    return Err("no agent pane".to_owned());
                }
                let deadline = Duration::from_secs(5);
                let send = System
                    .run(&Cmd::new("rex", deadline).args(["block", "send", "-b", block, text]))
                    .map_err(|e| e.to_string())?;
                if !send.success() {
                    return Err(format!("no agent pane: {}", send.stderr.trim()));
                }
                let _ = System.run(
                    &Cmd::new("rex", deadline).args(["block", "send-key", "-b", block, "Enter"]),
                );
                Ok(None)
            }
            Request::Copy(text) => shell::copy(text)
                .map(|()| Some("copied".to_owned()))
                .map_err(|e| e.to_string()),
            Request::EditDashboard => {
                let mut cmd =
                    Cmd::new(&self.bin, Duration::from_secs(10)).args(["dashboard", "edit"]);
                if let Some(anchor) = &self.anchor {
                    cmd = cmd.env("REX_BLOCK", anchor).env("REXOMP_ROLE", "master");
                }
                let out = System.run(&cmd).map_err(|e| e.to_string())?;
                if out.success() {
                    Ok(Some(
                        "the dashboard agent opened beside the master".to_owned(),
                    ))
                } else {
                    Err(out.stderr.trim().to_owned())
                }
            }
            Request::Plugin(name) => Err(format!("{name}: plugin actions come with plugins")),
            Request::Refresh(_) => Ok(None),
        }
    }

    fn source_env(&self) -> Vec<(String, String)> {
        let mut env = vec![
            ("REXOMP_PROJECT".to_owned(), self.project.clone()),
            (
                "REXOMP_ROOT_PATH".to_owned(),
                self.root.display().to_string(),
            ),
            (
                "REXOMP_STATE".to_owned(),
                self.dir.path().display().to_string(),
            ),
            ("REXOMP_SOURCE_PARAMS".to_owned(), "{}".to_owned()),
        ];
        if let Ok(worker) = self.worker() {
            env.push(("REXOMP_WORKTREE_PATH".to_owned(), worker.worktree));
            env.push(("REXOMP_SLUG".to_owned(), worker.slug));
        }
        env
    }

    fn look(&self) -> (Look, Option<String>) {
        let Some(sources) = rexomp_config::Sources::from_process(Some(rexomp_config::Project {
            root: self.root.clone(),
            name: self.project.clone(),
        })) else {
            return (Look::default(), None);
        };
        let Ok(mut loader) = self.loader.lock() else {
            return (Look::default(), None);
        };
        let loaded = loader.load(&sources, Duration::from_millis(500));
        let tree = loaded.config.tree();
        let style = match rexomp_config::get(tree, &["ui", "button_style"]).map(|n| &n.value) {
            Some(rexomp_config::Value::String(style)) => Some(style.as_str()),
            _ => None,
        };
        let icons = match rexomp_config::get(tree, &["ui", "icons"]).map(|n| &n.value) {
            Some(rexomp_config::Value::Boolean(icons)) => Some(*icons),
            _ => None,
        };
        let (look, warning) = Look::from_config(style, icons);
        // The loader drops a value its schema refuses: say so rather than silently use the default.
        let refused = loaded
            .diagnostics
            .iter()
            .find(|d| {
                d.severity != rexomp_config::Severity::Note
                    && (d.message.contains("button_style") || d.message.contains("ui.icons"))
            })
            .map(|d| format!("{}; buttons use {}", d.message, look.style.name()));
        (look, warning.or(refused))
    }

    fn cwd(&self, kind: &str) -> PathBuf {
        match kind {
            "worktree" => self
                .worker()
                .map_or_else(|_| self.root.clone(), |w| PathBuf::from(w.worktree)),
            "config" => self.config_dir.clone(),
            _ => self.root.clone(),
        }
    }
}
