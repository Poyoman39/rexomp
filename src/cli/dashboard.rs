//! `rexomp dashboard …` (§17, §18): the master's dashboard panes, the Work pane band, and the
//! `/rx-dashboard` agent edits them with. Built-in sources and action effects live here; the
//! renderer in `rexomp-tui` knows only definitions.

use std::collections::HashMap;
use std::fs;
use std::hash::Hash;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use clap::Subcommand;
use rexomp_client::health::CoreHealth;
use rexomp_client::layout::LayoutExec;
use rexomp_client::lifecycle::init::InitFiles;
use rexomp_client::lifecycle::restart::RestartCommand;
use rexomp_client::lifecycle::{Console, Failure, TabFiles};
use rexomp_client::pane::PaneSpec;
use rexomp_client::plugins::{ClientPlugins, LocalServices, Where};
use rexomp_client::rpc::{Core, CoreLink};
use rexomp_client::term::{TermDir, TermState};
use rexomp_client::updates::{self, UpdateFiles};
use rexomp_config::SetupProgress;
use rexomp_config::history::Versioned;
use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::ports::{Rex, WorktreeEntry};
use rexomp_domain::state::{PaneKind, RexompTab, RexompTabStatus, State};
use rexomp_exec::{Cmd, Detached, Runner, System};
use rexomp_git::parse::Parse;
use rexomp_memory::Kit;
use rexomp_plugin::api::{Consent, DataList};
use rexomp_plugin::builtin::zed::Zed;
use rexomp_plugin::host::Plugins;
use rexomp_proto::rpc::{ClientHello, PluginInvalidate, notification, topic};
use rexomp_rex::RexCli;
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::files::{DOCS, FileStamp, StateFiles};
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::overlay::Overlay;
use rexomp_store::paths::{Project, StateDir};
use rexomp_tui::button::{self, Look};
use rexomp_tui::dashboard::Request;
use rexomp_tui::data::SourceData;
use rexomp_tui::def::{self, BUILTINS, Definitions};
use rexomp_tui::screensaver::tab::{Place, TabLink};
use rexomp_tui::shell::{self, CommandRunner, Host, ShellConfig};
use rexomp_tui::templates::{self, BuiltinPanel, PanelTemplate};
use rexomp_tui::theme::Theme;
use serde_json::{Value, json};
use toml_edit::{DocumentMut, Item, Table};

use super::master::{Launch, MasterCli};
use super::shared::Shared;
use super::trigger::{Listing, TriggerCli};
use rexomp_core::session::Session;

/// A plugin source with no `refresh_every` hint.
const PLUGIN_EVERY: Duration = Duration::from_secs(60);

#[derive(Subcommand)]
pub enum DashboardCommand {
    /// Run a band: the dashboard (master; `--panel` once per panel of one Rex pane) or the Work
    /// pane of a rexompTab.
    Run {
        #[arg(long, default_value = "master")]
        view: String,
        #[arg(long)]
        slug: Option<String>,
        #[arg(long = "panel")]
        panels: Vec<String>,
        /// The staged definition while there is one, else the live one; reloaded like it.
        #[arg(long)]
        staging: bool,
    },
    /// Open the staged definition's view right of this agent, reloaded on every write; run
    /// again, it replaces that pane.
    Show {
        #[arg(long, default_value = "master", value_parser = ["master", "rexomp_tab"])]
        view: String,
        /// The rexompTab of `--view rexomp_tab`: by default `REXOMP_SLUG`, else the newest.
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
    #[command(name = "_panes", hide = true)]
    Panes,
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
    /// Open the dashboard agent in its own tab (`/rx-dashboard`); without a request it proposes
    /// ideas.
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
    #[command(
        about = "The built-in panel templates; with a name, its TOML fragment to copy into the staged dashboard.toml."
    )]
    Templates { name: Option<String> },
    #[command(about = "Render a built-in panel template on its sample data.")]
    Preview {
        name: String,
        #[arg(long, default_value_t = 100)]
        width: u16,
        #[arg(long, default_value_t = 40)]
        height: u16,
    },
    /// Hand the pings the masters hold over now: each master starts a turn with them.
    #[command(name = "deliver-inbox", hide = true)]
    DeliverInbox,
    #[command(name = "upgrade-failed", hide = true)]
    UpgradeFailed { name: String, reason: String },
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
        DashboardCommand::Run {
            view,
            slug,
            panels,
            staging,
        } => {
            let host = Arc::new(host(&view, slug.clone()));
            host.refresh_fragments();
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
                    panels,
                    project: session.project.clone(),
                    files: Self_::with_fragments(session, files.live()),
                    staged: staging.then(|| shell::Staged {
                        dir: files.staging_dir(),
                        files: Self_::with_fragments(session, files.staged()),
                    }),
                    // The whole config dir: definitions, source scripts and config.toml
                    // (`ui.button_style` applies live); and the plugins' panel fragments.
                    watch: vec![
                        session.config_home.join("rexomp"),
                        session.dir.path().join("cache").join("plugins"),
                    ],
                    cache,
                    idle_minutes: idle,
                    tab: build_tab_link(session, ctx),
                },
                host,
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
            let host = host(&view, slug);
            host.write_fragments();
            let def =
                Definitions::load(&Definitions::layers(&Self_::with_fragments(session, paths)))
                    .map_err(|errors| Self_::errors(&errors))?;
            let text = shell::render_text(def, &view, &session.project, &host, width, height);
            print!("{text}");
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Panes => open_panes(session, ctx, &files),
        DashboardCommand::Show { view, slug } => show(session, ctx, &view, slug, console),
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
            const MASTER: [(u16, u16); 3] = [(80, 24), (130, 24), (200, 24)];
            const TAB: [(u16, u16); 2] = [(80, 30), (120, 30)];
            let host = host("master", None);
            let slug = Self_::default_slug(session);
            let tab = slug.map(|slug| {
                let host = DashHost::new(session, ctx, "rexomp_tab", Some(slug.clone()));
                (slug, host)
            });
            let mut ids: Vec<String> = def
                .sources
                .keys()
                .map(|id| format!("command:{id}"))
                .collect();
            for id in shell::text_sources(def.clone(), "master", &session.project, &host, &MASTER) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            let (fetched, tab_fetched) = std::thread::scope(|scope| {
                let tab_fetched = tab.as_ref().map(|(_, tab_host)| {
                    let ids = shell::text_sources(
                        def.clone(),
                        "rexomp_tab",
                        &session.project,
                        tab_host,
                        &TAB,
                    );
                    let def = &def;
                    scope.spawn(move || shell::fetch(def, &ids, tab_host))
                });
                let fetched = shell::fetch(&def, &ids, &host);
                let tab_fetched = tab_fetched.map(|handle| {
                    handle
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                });
                (fetched, tab_fetched)
            });
            let mut failed = false;
            for id in def.sources.keys() {
                match &fetched[&format!("command:{id}")] {
                    Ok(data) => console.out(&format!(
                        "  source {id}: ok, {} items{}",
                        data.items.len(),
                        Self_::sample(data)
                    )),
                    Err(error) => {
                        failed = true;
                        console.out(&format!("  source {id}: FAILED: {error}"));
                    }
                }
            }
            for (width, height) in MASTER {
                console.out(&format!("\n--- master view at {width} columns ---"));
                let text = shell::render_fetched(
                    def.clone(),
                    "master",
                    &session.project,
                    &host,
                    &fetched,
                    width,
                    height,
                );
                console.out(text.trim_end());
            }
            if let (Some((slug, tab_host)), Some(tab_fetched)) = (&tab, &tab_fetched) {
                for (width, height) in TAB {
                    console.out(&format!(
                        "\n--- rexompTab view (the Work pane of {slug}) at {width} columns ---"
                    ));
                    let text = shell::render_fetched(
                        def.clone(),
                        "rexomp_tab",
                        &session.project,
                        tab_host,
                        tab_fetched,
                        width,
                        height,
                    );
                    console.out(text.trim_end());
                }
            }
            Ok(if failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            })
        }
        DashboardCommand::Apply => match apply_staged(session, ctx, &files)? {
            Staged::Applied(message) => {
                console.out(&message);
                if std::env::var_os("REXOMP_UPGRADE_TAB").is_some()
                    && get_upgrade_request(session).is_none()
                    && let Some(block) = &ctx.env.rex_block
                {
                    let place = ctx.rex.block_inspect(block)?;
                    ctx.rex
                        .window_close(&place.session_id, &place.block.window_id)?;
                }
                Ok(ExitCode::SUCCESS)
            }
            Staged::DryRunFailed(reason) => Err(Failure::new(1, reason)),
        },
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
            // From a rexompTab's Rex tab, "the pane" is that rexompTab's Work pane.
            let text = match std::env::var("REXOMP_SLUG") {
                Ok(slug)
                    if rexomp_domain::naming::role_from_env(std::env::var("REXOMP_ROLE").ok())
                        .as_deref()
                        == Some("rexomp_tab") =>
                {
                    format!(
                        "{text}\n\n(Asked from the Rex tab of rexompTab {slug}: unless the request names the dashboard, it is about the Work pane, `[views.rexomp_tab]`; `rexomp dashboard render --staging --view rexomp_tab --slug {slug} --width 80 --height 30` shows it.)"
                    )
                }
                _ => text,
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
                "ui.button_style = \"{}\", ui.icons = {}; change it with `rexomp config set ui.button_style <name>`",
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
        DashboardCommand::Templates { name: None } => {
            templates::TEMPLATES.iter().for_each(|template| {
                console.out(&format!(
                    "{}  (revision {})  {}",
                    template.name, template.revision, template.description
                ))
            });
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Templates { name: Some(name) } => {
            print!("{}", Self_::get_template(&name)?.toml);
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Preview {
            name,
            width,
            height,
        } => {
            use std::io::IsTerminal;
            let buf = Self_::get_template(&name)?
                .render_preview(width, height, shell::now_ms())
                .map_err(|errors| Self_::errors(&errors))?;
            let text = if std::io::stdout().is_terminal() {
                rexomp_tui::text::ansi(&buf)
            } else {
                rexomp_tui::text::plain(&buf)
            };
            print!("{text}");
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::UpgradeFailed { name, reason } => {
            let message = InboxMessage {
                id: OpId::next(SystemClock.millis(), fastrand::u128(..), None).to_string(),
                kind: MessageKind::Item,
                from: "dashboard".to_owned(),
                text: format!("Dashboard upgrade of {name} failed: {reason}"),
                reference: None,
            };
            Inbox::post(&session.dir, &message).map_err(|e| Failure::new(1, e.to_string()))?;
            console.out("sent to the master");
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::DeliverInbox => {
            let held = session.dir.path().join("inbox").join("held");
            let mut masters = 0;
            for master in fs::read_dir(&held)
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
            {
                let has_pings = fs::read_dir(master.path())
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
                    .any(|e| e.path().extension().is_some_and(|x| x == "json"));
                if has_pings {
                    fs::write(master.path().join(".deliver"), "")
                        .map_err(|e| Failure::new(1, e.to_string()))?;
                    masters += 1;
                }
            }
            console.out(&if masters == 0 {
                "no held messages".to_owned()
            } else {
                format!("handed the held messages over to {masters} master(s)")
            });
            Ok(ExitCode::SUCCESS)
        }
    }
}

enum Staged {
    Applied(String),
    DryRunFailed(String),
}

fn apply_staged(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    files: &Files,
) -> Result<Staged, Failure> {
    if !files.staging_dir().is_dir() {
        return Err(Failure::new(
            1,
            "nothing staged: `rexomp dashboard edit` starts a staged copy",
        ));
    }
    let staged = files.staged();
    let def = Definitions::load(&Definitions::layers(&staged))
        .map_err(|errors| Self_::errors(&errors))?;
    let host = DashHost::new(session, ctx, "master", None);
    let failure = def.sources.iter().find_map(|(id, source)| {
        CommandRunner::run(source, &host)
            .err()
            .map(|e| format!("source {id} fails its dry run: {e}; not applied"))
    });
    if let Some(reason) = failure {
        return Ok(Staged::DryRunFailed(reason));
    }
    let global = files.dir.join("dashboard.toml");
    let before = fs::read_to_string(&global).unwrap_or_default();
    let changed = files
        .live()
        .iter()
        .zip(&staged)
        .map(|(live, staged)| {
            let file = Versioned::new(live);
            let now = file.read().map_err(|e| Failure::new(1, e.to_string()))?;
            let next = fs::read_to_string(staged)
                .ok()
                .map(|text| rexomp_tui::migrate::upgrade(&text).unwrap_or(text));
            if now == next {
                return Ok(None);
            }
            match &next {
                Some(text) => file.write(text, false),
                None => file.remove().map(drop),
            }
            .map(|()| Some(live.display().to_string()))
            .map_err(|e| Failure::new(1, e.to_string()))
        })
        .filter_map(Result::transpose)
        .collect::<Result<Vec<_>, Failure>>()?;
    let upgraded = get_upgraded(&before, &fs::read_to_string(&global).unwrap_or_default());
    if !upgraded.is_empty() {
        let progress = SetupProgress::load(&session.config_home);
        let names = progress
            .upgraded
            .iter()
            .cloned()
            .chain(
                upgraded
                    .into_iter()
                    .filter(|name| !progress.upgraded.contains(name)),
            )
            .collect();
        SetupProgress {
            upgraded: names,
            ..progress
        }
        .save(&session.config_home)
        .map_err(|e| Failure::new(1, e.to_string()))?;
    }
    Ok(Staged::Applied(if changed.is_empty() {
        "nothing to apply: the staged definition is the live one".to_owned()
    } else {
        format!(
            "applied {} (previous version kept; `rexomp dashboard undo` restores it)",
            changed.join(", ")
        )
    }))
}

pub(super) fn apply_templates(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    picked: &[&PanelTemplate],
    console: &mut dyn Console,
) -> Result<String, Failure> {
    let files = Files::new(session);
    files.seed().map_err(|e| Failure::new(1, e.to_string()))?;
    let global = files.staging_dir().join("dashboard.toml");
    let text = stage_templates(&fs::read_to_string(&global).unwrap_or_default(), picked)
        .map_err(|e| Failure::new(1, e))?;
    let text = rexomp_tui::migrate::upgrade(&text).unwrap_or(text);
    fs::write(&global, text).map_err(|e| Failure::new(1, e.to_string()))?;
    let names = picked
        .iter()
        .map(|template| template.name)
        .collect::<Vec<_>>()
        .join(", ");
    match apply_staged(session, ctx, &files)? {
        Staged::Applied(message) => Ok(message),
        Staged::DryRunFailed(reason) if ctx.env.rex_block.is_some() => {
            MasterCli::dashboard(
                ctx,
                None,
                &format!(
                    "Finish setting up the staged templates {names}: fill in their user values, then run check and apply."
                ),
                console,
            )?;
            Ok(format!(
                "{reason}: {names} left staged, the dashboard agent opened to finish them"
            ))
        }
        Staged::DryRunFailed(reason) => Err(Failure::new(
            1,
            format!("{reason}: {names} left staged, `rexomp dashboard edit` finishes them"),
        )),
    }
}

pub(super) fn get_installed(session: &Session) -> Vec<String> {
    get_effective(session)
        .map(|def| get_installed_in(&def))
        .unwrap_or_default()
}

fn get_effective(session: &Session) -> Option<def::Definition> {
    Definitions::load(&Definitions::layers(&Self_::with_fragments(
        session,
        Files::new(session).live(),
    )))
    .ok()
}

fn get_installed_in(def: &def::Definition) -> Vec<String> {
    templates::TEMPLATES
        .iter()
        .filter(|template| {
            template
                .panels
                .iter()
                .all(|id| def.panels.contains_key(*id))
        })
        .map(|template| template.name.to_owned())
        .collect()
}

fn stage_templates(staged: &str, picked: &[&PanelTemplate]) -> Result<String, String> {
    let templates = picked
        .iter()
        .map(|template| {
            template
                .toml
                .parse::<DocumentMut>()
                .map_err(|e| format!("the {} template: {e}", template.name))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut doc = templates.iter().flat_map(get_entries).try_fold(
        staged
            .parse::<DocumentMut>()
            .map_err(|e| format!("the staged dashboard.toml: {e}"))?,
        add_missing,
    )?;
    let ids = picked
        .iter()
        .flat_map(|template| template.panels.iter().copied())
        .collect::<Vec<_>>();
    let master = doc
        .entry("views")
        .or_insert_with(get_implicit_table)
        .as_table_mut()
        .and_then(|views| {
            views
                .entry("master")
                .or_insert_with(get_implicit_table)
                .as_table_mut()
        })
        .ok_or("`views.master` is not a table in the staged dashboard.toml")?;
    let without_layouts = !master.contains_key("layouts");
    let layouts = match master.get_mut("layouts") {
        Some(layouts) => layouts,
        None => master
            .entry("layouts")
            .or_insert(get_default_master("layouts")?),
    };
    get_roots(layouts).into_iter().for_each(|root| {
        add_panels(root, &ids);
    });
    if without_layouts && !master.contains_key("panes") {
        master.insert("panes", get_default_master("panes")?);
    }
    if let Some(panes) = master.get_mut("panes").and_then(Item::as_value_mut) {
        add_panes(panes, picked);
    }
    let recorded = doc
        .entry("templates")
        .or_insert_with(|| Item::Table(Table::new()))
        .as_table_mut()
        .ok_or("`templates` is not a table in the staged dashboard.toml")?;
    recorded.extend(
        picked
            .iter()
            .map(|template| (template.name, i64::from(template.revision))),
    );
    Ok(doc.to_string())
}

fn get_recorded(text: &str, table: &str) -> HashMap<String, u32> {
    text.parse::<DocumentMut>()
        .ok()
        .and_then(|doc| {
            doc.get(table)?.as_table().map(|table| {
                table
                    .iter()
                    .filter_map(|(name, item)| {
                        Some((name.to_owned(), u32::try_from(item.as_integer()?).ok()?))
                    })
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn get_upgraded(before: &str, after: &str) -> Vec<String> {
    let old = get_recorded(before, "templates");
    let new = get_recorded(after, "templates");
    let panels = before
        .parse::<DocumentMut>()
        .ok()
        .and_then(|doc| {
            doc.get("panels")?
                .as_table()
                .map(|table| table.iter().map(|(id, _)| id.to_owned()).collect())
        })
        .unwrap_or_else(Vec::new);
    templates::TEMPLATES
        .iter()
        .filter(|template| {
            new.get(template.name).copied().unwrap_or(0)
                > old.get(template.name).copied().unwrap_or(0)
        })
        .filter(|template| {
            old.contains_key(template.name)
                || template
                    .panels
                    .iter()
                    .all(|id| panels.iter().any(|panel| panel == id))
        })
        .map(|template| template.name.to_owned())
        .collect()
}

const FIRST_VERSION: &str = "1.0.0-rc.1";

fn get_missing_panels(
    user: &[DocumentMut],
    master: &def::View,
    recorded: &HashMap<String, u32>,
) -> Vec<&'static BuiltinPanel> {
    let custom_master = user.iter().any(|doc| {
        doc.get("views")
            .and_then(|views| views.get("master"))
            .is_some_and(|view| view.get("panes").is_some() || view.get("layouts").is_some())
    });
    let original = Definitions::load(&Definitions::layers(&[])).ok();
    let original_master = original.as_ref().and_then(|def| def.views.get("master"));
    templates::BUILTIN_PANELS
        .iter()
        .filter(|_| custom_master)
        .filter(|panel| {
            rexomp_tui::onboarding::is_new(
                panel.since,
                Some(FIRST_VERSION),
                env!("CARGO_PKG_VERSION"),
            )
        })
        .filter(|panel| !recorded.contains_key(panel.id))
        .filter(|panel| original_master.is_some_and(|view| has_view_panel(view, panel.id)))
        .filter(|panel| !has_view_panel(master, panel.id))
        .collect()
}

fn has_view_panel(view: &def::View, id: &str) -> bool {
    view.panes
        .iter()
        .any(|group| group.panels().iter().any(|panel| panel == id))
        || view
            .layouts
            .iter()
            .any(|layout| has_layout_panel(&layout.root, id))
}

fn has_layout_panel(node: &def::Node, id: &str) -> bool {
    match node {
        def::Node::Panel(panel) => panel == id,
        def::Node::Row { row: nodes, .. } | def::Node::Col { col: nodes, .. } => {
            nodes.iter().any(|node| has_layout_panel(node, id))
        }
    }
}

fn get_customized_panels(
    user: &[DocumentMut],
    recorded: &HashMap<String, u32>,
) -> Vec<&'static BuiltinPanel> {
    templates::BUILTIN_PANELS
        .iter()
        .filter(|panel| {
            user.iter().any(|doc| {
                doc.get("panels")
                    .and_then(|panels| panels.get(panel.id))
                    .is_some()
            })
        })
        .filter(|panel| recorded.get(panel.id).copied().unwrap_or(1) < panel.revision)
        .collect()
}

fn to_change_notes(changes: &[(u32, &str)], installed: u32) -> String {
    changes
        .iter()
        .filter(|(revision, _)| *revision > installed)
        .map(|(revision, note)| format!("\n  - revision {revision}: {note}"))
        .collect()
}

pub(super) struct UpgradeRequest {
    pub(super) templates: Vec<&'static str>,
    pub(super) panels: Vec<&'static str>,
    pub(super) text: String,
}

pub(super) fn get_upgrade_request(session: &Session) -> Option<UpgradeRequest> {
    let files = Files::new(session);
    let global = fs::read_to_string(files.dir.join("dashboard.toml")).unwrap_or_default();
    let recorded = get_recorded(&global, "templates");
    let builtins = get_recorded(&global, "builtins");
    let user = files
        .live()
        .iter()
        .filter_map(|path| fs::read_to_string(path).ok()?.parse::<DocumentMut>().ok())
        .collect::<Vec<_>>();
    let effective = get_effective(session);
    let outdated = templates::get_outdated(
        &effective.as_ref().map(get_installed_in).unwrap_or_default(),
        &recorded,
    );
    let missing = effective
        .as_ref()
        .and_then(|def| def.views.get("master"))
        .map_or_else(Vec::new, |master| {
            get_missing_panels(&user, master, &builtins)
        });
    let customized = get_customized_panels(&user, &builtins);
    (!outdated.is_empty() || !missing.is_empty() || !customized.is_empty()).then(|| {
        let template_steps = (!outdated.is_empty()).then(|| {
            let list = outdated
                .iter()
                .map(|template| {
                    let installed = recorded.get(template.name).copied();
                    format!(
                        "- {}: installed revision {}, new revision {}{}",
                        template.name,
                        installed.map_or_else(|| "none".to_owned(), |revision| revision.to_string()),
                        template.revision,
                        to_change_notes(template.changes, installed.unwrap_or(0))
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!(
                "Built-in templates:\n\n{list}\n\nFor each template:\n1. Print its new fragment with `rexomp dashboard templates <name>`.\n2. Merge it into the staged `dashboard.toml` (its panels, sources and styles), keeping the user's own customizations, so that each change note listed under it is ported.\n3. Set `[templates] <name> = <new revision>` in the staged `dashboard.toml`."
            )
        });
        let missing_steps = (!missing.is_empty()).then(|| {
            let list = missing
                .iter()
                .map(|panel| format!("- {}: revision {}, new since {}", panel.id, panel.revision, panel.since))
                .collect::<Vec<_>>()
                .join("\n");
            format!(
                "Built-in panels missing from the user's master view:\n\n{list}\n\nFor each missing panel:\n1. Add its id to `views.master.panes` and to the root of every `views.master.layouts` entry, in each staged file that sets them, where the built-in default places it.\n2. Set `[builtins] <id> = <revision>` in the staged `dashboard.toml`."
            )
        });
        let customized_steps = (!customized.is_empty()).then(|| {
            let list = customized
                .iter()
                .map(|panel| {
                    let installed = builtins.get(panel.id).copied().unwrap_or(1);
                    format!(
                        "- {}: installed revision {installed}, new revision {}{}",
                        panel.id,
                        panel.revision,
                        to_change_notes(panel.changes, installed)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            format!(
                "Built-in panels the user customized:\n\n{list}\n\nFor each customized panel:\n1. Read the built-in panel in the built-in default and port each change note listed under it into the user's `[panels.<id>]`, keeping the user's own customizations.\n2. Set `[builtins] <id> = <new revision>` in the staged `dashboard.toml`."
            )
        });
        let steps = [template_steps, missing_steps, customized_steps]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n\n");
        UpgradeRequest {
            templates: outdated.iter().map(|template| template.name).collect(),
            panels: missing.iter().chain(&customized).map(|panel| panel.id).collect(),
            text: format!(
                "Upgrade these built-in dashboard templates and panels to their new revision. Never ask the user any question.\n\n{steps}\n\nWhen a change note needs fields that a panel's custom `command:` source does not provide, adapt its script under `~/.config/rexomp/sources/` to provide them.\n\nIf a template or panel cannot be upgraded, or one of its change notes cannot be ported (for example when a `command:` script cannot provide the fields it needs), leave it out of the apply and run `rexomp dashboard upgrade-failed <name> '<reason>'` before applying.\n\nThen run `rexomp dashboard check`, then `rexomp dashboard apply` (apply keeps the previous file in `.history/`, `rexomp dashboard undo` restores it). A successful apply with every template and panel upgraded closes this tab."
            ),
        }
    })
}

fn get_entries(doc: &DocumentMut) -> impl Iterator<Item = (&str, &str, &Item)> {
    doc.iter()
        .filter_map(|(group, item)| Some((group, item.as_table()?)))
        .flat_map(|(group, table)| table.iter().map(move |(key, item)| (group, key, item)))
}

fn add_missing(
    mut doc: DocumentMut,
    (group, key, item): (&str, &str, &Item),
) -> Result<DocumentMut, String> {
    doc.entry(group)
        .or_insert_with(get_implicit_table)
        .as_table_mut()
        .ok_or_else(|| format!("`{group}` is not a table in the staged dashboard.toml"))?
        .entry(key)
        .or_insert_with(|| to_appended(item));
    Ok(doc)
}

fn to_appended(item: &Item) -> Item {
    item.as_table().map_or_else(
        || item.clone(),
        |table| {
            let mut copy = table.clone();
            copy.set_position(None);
            copy.decor_mut().clear();
            Item::Table(copy)
        },
    )
}

fn get_implicit_table() -> Item {
    let mut table = Table::new();
    table.set_implicit(true);
    Item::Table(table)
}

fn get_default_master(key: &str) -> Result<Item, String> {
    def::DEFAULT
        .parse::<DocumentMut>()
        .map_err(|e| e.to_string())?
        .get("views")
        .and_then(|views| views.get("master"))
        .and_then(|master| master.get(key))
        .cloned()
        .ok_or_else(|| format!("the default dashboard has no master {key}"))
}

fn get_roots(layouts: &mut Item) -> Vec<&mut toml_edit::Value> {
    match layouts {
        Item::ArrayOfTables(tables) => tables
            .iter_mut()
            .filter_map(|table| table.get_mut("root").and_then(Item::as_value_mut))
            .collect(),
        Item::Value(toml_edit::Value::Array(array)) => array
            .iter_mut()
            .filter_map(|layout| layout.as_inline_table_mut()?.get_mut("root"))
            .collect(),
        _ => Vec::new(),
    }
}

fn add_panels(root: &mut toml_edit::Value, ids: &[&str]) -> bool {
    let missing = ids
        .iter()
        .copied()
        .filter(|id| !has_panel(root, id))
        .collect::<Vec<_>>();
    !missing.is_empty() && (add_after_active(root, &missing) || add_to_first_col(root, &missing))
}

fn add_panes(panes: &mut toml_edit::Value, picked: &[&PanelTemplate]) {
    let missing = picked
        .iter()
        .flat_map(|template| template.panels.iter().map(|id| (template.overview, *id)))
        .filter(|(_, id)| !has_panel(panes, id))
        .collect::<Vec<_>>();
    let group = match panes {
        toml_edit::Value::Array(array) => array.iter_mut().find_map(toml_edit::Value::as_array_mut),
        _ => None,
    };
    let grouped = group.is_some();
    if let Some(group) = group {
        group.extend(
            missing
                .iter()
                .filter(|(overview, _)| *overview)
                .map(|(_, id)| *id),
        );
    }
    let rest = missing
        .iter()
        .filter(|(overview, _)| !(grouped && *overview))
        .map(|(_, id)| *id)
        .collect::<Vec<_>>();
    if !rest.is_empty()
        && !add_after_active(panes, &rest)
        && let toml_edit::Value::Array(array) = panes
    {
        array.extend(rest.iter().copied());
    }
}

fn has_panel(value: &toml_edit::Value, id: &str) -> bool {
    match value {
        toml_edit::Value::Array(array) => array
            .iter()
            .any(|item| item.as_str() == Some(id) || has_panel(item, id)),
        toml_edit::Value::InlineTable(table) => table.iter().any(|(_, item)| has_panel(item, id)),
        _ => false,
    }
}

fn add_after_active(value: &mut toml_edit::Value, ids: &[&str]) -> bool {
    match value {
        toml_edit::Value::Array(array)
            if array.iter().any(|item| item.as_str() == Some("active")) =>
        {
            *array = array
                .iter()
                .flat_map(|item| {
                    let after = if item.as_str() == Some("active") {
                        ids
                    } else {
                        &[]
                    };
                    std::iter::once(item.clone())
                        .chain(after.iter().map(|id| toml_edit::Value::from(*id)))
                })
                .collect();
            true
        }
        toml_edit::Value::Array(array) => array.iter_mut().any(|item| add_after_active(item, ids)),
        toml_edit::Value::InlineTable(table) => table
            .iter_mut()
            .any(|(_, item)| add_after_active(item, ids)),
        _ => false,
    }
}

fn add_to_first_col(value: &mut toml_edit::Value, ids: &[&str]) -> bool {
    match value {
        toml_edit::Value::InlineTable(table) => match table.get_mut("col") {
            Some(toml_edit::Value::Array(col)) => {
                *col = col
                    .iter()
                    .cloned()
                    .chain(ids.iter().map(|id| toml_edit::Value::from(*id)))
                    .collect();
                true
            }
            _ => table
                .iter_mut()
                .any(|(_, item)| add_to_first_col(item, ids)),
        },
        toml_edit::Value::Array(array) => array.iter_mut().any(|item| add_to_first_col(item, ids)),
        _ => false,
    }
}

/// Helpers that format for the agent and the CLI.
struct Self_;

impl Self_ {
    /// The plugins' panel fragments go below the user's files (§18.2).
    fn with_fragments(session: &Session, files: Vec<PathBuf>) -> Vec<PathBuf> {
        ClientPlugins::catalog(&session.config_home.join("rexomp"))
            .entries
            .iter()
            .map(|entry| DashHost::fragment(&session.dir, &entry.name))
            .chain(files)
            .collect()
    }

    /// The rexompTab a Work pane view is about: the asking one, else the newest live one.
    fn default_slug(session: &Session) -> Option<String> {
        std::env::var("REXOMP_SLUG").ok().or_else(|| {
            Overlay::read(&session.dir, &Kit).ok().and_then(|o| {
                o.state
                    .rexomp_tabs
                    .iter()
                    .filter(|w| w.status != RexompTabStatus::Wrapped)
                    .max_by_key(|w| w.created_at)
                    .map(|w| w.slug.clone())
            })
        })
    }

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

    fn get_template(name: &str) -> Result<&'static templates::PanelTemplate, Failure> {
        templates::get_template(name).ok_or_else(|| {
            Failure::new(
                1,
                format!(
                    "no template {name} (one of {})",
                    templates::TEMPLATES
                        .iter()
                        .map(|template| template.name)
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
        })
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
source; a view's `layouts` replace the default's whole, and so do `panes` (`layouts` without `panes` drop the default's `panes`), and every other array; \
\"...\" in an array stands for the default's array at that key, in place (`buttons = [\"...\", {{ key = \"t\", … }}]` adds a button after the inherited ones; an added key an inherited button uses is an error). Scripts for command sources go in ~/.config/rexomp/sources/.\n\n\
[views.master|rexomp_tab] (master: the dashboard panes of the master's Rex tab; rexomp_tab: the Work pane of each rexompTab's Rex tab) header = {{ left, right }}, \
footer: a template or styled parts [{{ text, style }}] (`{{keys}}` = the focused zone's keys); frame = rounded|rule; \
keys = {{ q = {{ action = \"quit\" }} }}; [[views.<v>.layouts]] when = \"<expr over width, height>\", \
root = {{ row|col = [panel ids or nested {{ row|col = …, size }}] }}; size = \"fill\" | N columns | {{ pct, min, max, fit = \"width - need\" }}.\n\
[views.master] panes = [\"<panel id>\" | [\"<panel id>\", …], …]: the Rex panes stacked on top of the master tab's right column, top to bottom. \
A string is one panel alone, drawn without its title or frame (the Rex pane header shows its title), sharing the height \
left (unless its height.max is a number); an array stacks panels in one pane labeled \"Overview\" (each under its title, no frame), as high as \
their rows unless one has height.fill. Without `panes`, each \
panel of the layout is its own pane. The master view's header and footer are not drawn there; changes to `panes` apply at the next master start.\n\n\
[panels.<id>] title, widget, source, filter (expr), sort = [{{field, order = asc|desc}}], height = {{ min, max = N|\"rows\"|\"rows+N\", priority }}, \
number_rows, row_keys = digits|d|none, row_action (one action, or a list: the first whose `when` holds), \
row_icons = [{{ key, kind, action, target, text, command, pane, confirm, when }}] (clickable kind glyphs after a row's text, when over the row; keys while it is focused), \
keys = {{ <key> = action }}, empty, hide_when = empty|source_missing|never|<expr>, \
overflow, header, footer, hint (templates), group_by + groups, frame = rounded|rule|none, border, title_style (styles), \
icon (Nerd Font glyph before the title, dropped when ui.icons = false), height.fill = true (takes the room left), \
filterable = true (`/` fuzzy-filters rows; `{{filter}}`), keep = <expr> (rows always shown, past the `/` filter and a section's height.max row cap), buttons = [{{ key, label, kind, action, target, text, command, pane, confirm, when, enabled, row }}] \
(label, kind, when and enabled are templates over the panel's source; row = true: the button acts on the focused row, its templates and \
when see that row's fields, a false `when` hides it (two buttons may share a key with exclusive `when`s), and it is inactive while no row of the panel is focused; kinds: editor, vscode, ticket, browser, pr, tab, new, remove, task, \
start, rebase, finish, close, review, action), button_items = {{ source, filter, key, label, kind, action, … }} (one button per row).\n\
Widgets: {widgets}.\n  table: columns = [{{ field, format, style, flex, max = N|\"content\", min, width, protect, drop, hide_below, align = left|right, icons, \
parts = [{{ text = \"<template over the row>\", style }}] (one cell of differently styled parts, e.g. \"{{task|· }}\" then \"{{task}}\") }}]\n  \
list: line = \"<template per item>\", style\n  kv: items {{key, value, format?}} or meta\n  meter: items {{label, pct, resets_at?, text?}}\n  \
sparkline: field, window\n  text: source text (markdown: # headings, - lists, `code`)\n  log: items {{line}}, window, highlight\n  badges: items {{label}}, style\n  buttons: buttons only (ui.button_style draws them)\n  \
sections: sections = [panel ids] drawn one under the other inside this panel, each under its icon and title, styled by that panel's title_style (the Work pane); a section's height.max = N caps its rows, the rest behind … N more, reached by the selection\n\n\
Templates: {{path}}, {{path|format}}, {{flag|text if set}}, {{flag|then|else}}, {{meta.x}}, {{source:<id>|count}}, {{source:<id>/meta.x}}, {{project}}, {{now|time}}, \
{{fetched_at|ago}}, {{stale| · stale}}, {{refreshing|…}}.\nFormats: {formats}, trunc:N, join:SEP, \"#{{}}\" patterns.\nStyles: {styles}; \
style = \"bold green\" or {{ by = \"<field>\", map = {{ value = \"style\" }}, default }}; \
colors also as #rrggbb, backgrounds as bg:<color>. [styles] selected (the focused row), selected_inactive, hovered (the row with an action under the mouse).\n\
Expressions: comparisons, &&, ||, !, in [..], + -, field paths (row fields, meta.x, width, height, need).\n\
Actions: {actions}. jump target \"{{rexomp_tab}}\"; open_url target; run command = [argv] (pane = true for a service pane); \
send_to_master text; send_to_agent target (a block) + text; copy text; open_editor target (a path, editor.command); \
quit; confirm = \"question\". `when` may hold templates: \"{{source:git.commits/meta.behind}} > 0\".\n\n\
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
            let sample = ["master", "rexomp_tab"]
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

/// What `rexomp_tabs.active` shows of a rexompTab's agent.
struct TabActivity {
    status: &'static str,
    group: &'static str,
    activity: String,
    closed: bool,
}

/// Built-in sources and action effects for a band.
struct DashHost {
    dir: StateDir,
    root: PathBuf,
    project: String,
    config_dir: PathBuf,
    config_home: PathBuf,
    bin: PathBuf,
    view: String,
    slug: Option<String>,
    /// The agent block the band belongs to, where its panes anchor.
    anchor: Option<String>,
    rex: RexCli,
    git_deadline: Duration,
    /// Keeps the last good config file when an edit breaks it.
    loader: std::sync::Mutex<rexomp_config::Loader>,
    /// `editor.command` resolved, or why it cannot run.
    editor: Result<rexomp_client::editor::Editor, String>,
    gh_deadline: Duration,
    tasks_config: TasksConfig,
    ask: bool,
    /// Per transcript: tokens and dollars so far.
    usage: Tails<(u64, f64)>,
    /// Per transcript: the details of the last `todo` result.
    todos: Tails<Option<Value>>,
    /// Per transcript: the last report written to `agent://…`.
    reports: Tails<Option<String>>,
    /// Per transcript: the last assistant model, and the last `model_change`.
    models: Tails<(Option<String>, Option<String>)>,
    /// The state without memory, shared by the sources of one fetch round.
    states: Memo<(), Stamps, Arc<State>>,
    /// The state with memory, for the sources that show it.
    full_states: Memo<(), Stamps, Arc<State>>,
    /// The core's `agent.status`, shared by the sources of one fetch round.
    agents: Memo<(), (), Arc<Value>>,
    /// `git status --porcelain=v2 --branch` per worktree, shared by `git.status` and
    /// `rexomp_tab.upstream`.
    statuses: Memo<PathBuf, [Option<SystemTime>; 2], Arc<str>>,
    /// `git.commits` per worktree, kept while HEAD and the base stay.
    branches: Memo<PathBuf, String, Arc<Branch>>,
    /// `rexomp_tabs.worktrees`' diffstat against the worktree and commits behind the base.
    stats: Memo<PathBuf, String, Arc<(String, u64)>>,
    /// The enabled plugins, rebuilt when `plugins.enabled` changes.
    plugins: std::sync::Mutex<DashPlugins>,
    /// The shell's refetch, once it watches: plugin sources to fetch again now.
    refetch: Refetch,
    /// `data/list` answers, for refresh hints.
    lists: std::sync::Mutex<HashMap<String, DataList>>,
    system: Option<Mutex<sysinfo::System>>,
}

/// The shell's refetch, set once it watches.
type Refetch = Arc<std::sync::OnceLock<Box<dyn Fn(String) + Send + Sync>>>;

type Stamps = [Option<FileStamp>; DOCS];

/// Commits since the fork with their diffstat, and how far the base moved on.
struct Branch {
    log: String,
    stat: String,
    behind: u64,
}

/// Values kept per key while their tag stays and for at most `ttl`. The lock is held while a value
/// is computed, so concurrent fetches wait for one computation instead of repeating it.
struct Memo<K, T, V> {
    ttl: Duration,
    slots: Mutex<HashMap<K, (Instant, T, V)>>,
}

impl<K: Eq + Hash, T: PartialEq, V: Clone> Memo<K, T, V> {
    fn new(ttl: Duration) -> Memo<K, T, V> {
        Memo {
            ttl,
            slots: Mutex::new(HashMap::new()),
        }
    }

    fn get<E>(&self, key: K, tag: T, compute: impl FnOnce() -> Result<V, E>) -> Result<V, E> {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, seen, value)) = slots.get(&key)
            && *seen == tag
            && at.elapsed() < self.ttl
        {
            return Ok(value.clone());
        }
        let value = compute()?;
        slots.insert(key, (Instant::now(), tag, value.clone()));
        Ok(value)
    }
}

/// What a scan of a growing jsonl file has seen so far.
struct Tail<S> {
    offset: u64,
    /// The scan started inside a line, which is skipped.
    mid_line: bool,
    seen: S,
}

/// Line scans of growing jsonl files: each file is read only past where its last scan stopped,
/// from scratch when it shrank.
struct Tails<S> {
    /// How far from its end a file is first read.
    window: u64,
    files: Mutex<HashMap<PathBuf, Tail<S>>>,
}

impl<S: Clone + Default> Tails<S> {
    fn new(window: u64) -> Tails<S> {
        Tails {
            window,
            files: Mutex::new(HashMap::new()),
        }
    }

    /// Feeds `each` the whole lines added since the last scan, and returns what it has seen.
    fn scan(&self, path: &Path, mut each: impl FnMut(&mut S, &str)) -> Option<S> {
        let mut file = fs::File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        let start = |len: u64| Tail {
            offset: len.saturating_sub(self.window),
            mid_line: len > self.window,
            seen: S::default(),
        };
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        let tail = files.entry(path.to_owned()).or_insert_with(|| start(len));
        if len < tail.offset {
            *tail = start(len);
        }
        let mut chunk = Vec::new();
        file.seek(SeekFrom::Start(tail.offset)).ok()?;
        file.take(len - tail.offset).read_to_end(&mut chunk).ok()?;
        // Only whole lines count: a line still being written is read next time.
        let complete = chunk.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let from = if tail.mid_line {
            chunk[..complete]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(0, |i| i + 1)
        } else {
            0
        };
        for line in chunk[from..complete].split(|&b| b == b'\n') {
            if let Ok(line) = std::str::from_utf8(line)
                && !line.is_empty()
            {
                each(&mut tail.seen, line);
            }
        }
        if complete > 0 {
            tail.mid_line = false;
        }
        tail.offset += complete as u64;
        Some(tail.seen.clone())
    }
}

struct DashPlugins {
    enabled: Vec<String>,
    plugins: Arc<Plugins>,
}

/// `[worktree.tasks]` (rexomp 0.x): Zed's file, the pinned names (1–9), and own tasks.
#[derive(Default)]
struct TasksConfig {
    zed_tasks: Option<String>,
    pinned: Vec<String>,
    list: Vec<Value>,
}

impl TasksConfig {
    fn from(config: &rexomp_config::Config) -> TasksConfig {
        let at = |key: &str| {
            rexomp_config::get(config.tree(), &["worktree", "tasks", key])
                .map(|n| json_of(&n.value))
        };
        TasksConfig {
            zed_tasks: at("zed_tasks").and_then(|v| v.as_str().map(str::to_owned)),
            pinned: at("pinned")
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default(),
            list: at("list")
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default(),
        }
    }
}

fn json_of(value: &rexomp_config::Value) -> Value {
    use rexomp_config::Value as V;
    match value {
        V::String(s) | V::Datetime(s) => Value::String(s.clone()),
        V::Integer(n) => Value::from(*n),
        V::Float(f) => Value::from(*f),
        V::Boolean(b) => Value::Bool(*b),
        V::Array(items) => Value::Array(items.iter().map(json_of).collect()),
        V::Table(tree) => Value::Object(
            tree.iter()
                .map(|(k, node)| (k.clone(), json_of(&node.value)))
                .collect(),
        ),
    }
}

impl DashHost {
    fn new(
        session: &Session,
        ctx: &rexomp_client::lifecycle::Ctx<'_>,
        view: &str,
        slug: Option<String>,
    ) -> DashHost {
        let timeouts = session.config.timeouts();
        let host = DashHost {
            dir: session.dir.clone(),
            root: session.root.clone(),
            project: session.project.clone(),
            config_dir: session.config_home.join("rexomp"),
            config_home: session.config_home.clone(),
            bin: ctx.env.bin.clone(),
            view: view.to_owned(),
            slug,
            anchor: std::env::var("REXOMP_ANCHOR_BLOCK")
                .ok()
                .or_else(|| ctx.env.rex_block.clone()),
            rex: RexCli::new(timeouts.rex),
            git_deadline: timeouts.git,
            loader: std::sync::Mutex::new(rexomp_config::Loader::default()),
            editor: rexomp_client::editor::Editor::from_config(&session.config),
            gh_deadline: timeouts.gh,
            tasks_config: TasksConfig::from(&session.config),
            ask: session.config.ask_enabled(),
            usage: Tails::new(u64::MAX),
            todos: Tails::new(u64::MAX),
            reports: Tails::new(u64::MAX),
            models: Tails::new(256 * 1024),
            states: Memo::new(Duration::from_secs(1)),
            full_states: Memo::new(Duration::from_secs(1)),
            agents: Memo::new(Duration::from_secs(1)),
            statuses: Memo::new(Duration::from_secs(60)),
            branches: Memo::new(Duration::MAX),
            stats: Memo::new(Duration::from_secs(60)),
            plugins: std::sync::Mutex::new(DashPlugins {
                enabled: session.config.plugins_enabled(),
                plugins: Arc::clone(&session.plugins),
            }),
            refetch: Arc::default(),
            lists: std::sync::Mutex::new(HashMap::new()),
            system: sysinfo::System::new_with_specifics(
                sysinfo::RefreshKind::nothing()
                    .with_cpu(sysinfo::CpuRefreshKind::nothing().with_usage()),
            )
            .ok()
            .map(Mutex::new),
        };
        host.forward(&session.plugin_services);
        host
    }

    /// A plugin's `data/invalidate`, from a plugin run here, refetches in this band.
    fn forward(&self, services: &LocalServices) {
        let refetch = Arc::clone(&self.refetch);
        services.on_invalidate(move |plugin, source| {
            if let Some(refetch) = refetch.get() {
                refetch(format!("plugin:{plugin}/{source}"));
            }
        });
    }

    fn plugins_now(&self) -> Arc<Plugins> {
        self.plugins
            .lock()
            .map(|p| Arc::clone(&p.plugins))
            .unwrap_or_else(|poisoned| Arc::clone(&poisoned.into_inner().plugins))
    }

    /// `$STATE/cache/plugins/<plugin>.panels.toml`: a plugin's suggested panels (§18.2).
    fn fragment(dir: &StateDir, plugin: &str) -> PathBuf {
        dir.path()
            .join("cache")
            .join("plugins")
            .join(format!("{plugin}.panels.toml"))
    }

    /// Asks each enabled source plugin for its sources and panels, in the background: the
    /// fragments land as files, which the band's watch picks up.
    fn refresh_fragments(self: &Arc<Self>) {
        let host = Arc::clone(self);
        std::thread::spawn(move || host.write_fragments());
    }

    fn write_fragments(&self) {
        let plugins = self.plugins_now();
        let catalog = ClientPlugins::catalog(&self.config_dir);
        for entry in &catalog.entries {
            let file = Self::fragment(&self.dir, &entry.name);
            let panels = match plugins.data_list(&entry.name) {
                Ok(list) => {
                    let panels = list.default_panels.clone();
                    if let Ok(mut lists) = self.lists.lock() {
                        lists.insert(entry.name.clone(), list);
                    }
                    panels
                }
                Err(_) => None,
            };
            match panels.map(|text| rexomp_tui::migrate::upgrade(&text).unwrap_or(text)) {
                Some(text) if fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) => {
                    if let Some(parent) = file.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = fs::write(&file, text);
                }
                Some(_) => {}
                None => {
                    let _ = fs::remove_file(&file);
                }
            }
        }
    }

    /// Built-in sources derived from the state, fetched again on `state.changed`.
    const STATE_SOURCES: [&str; 12] = [
        "builtin:rexomp_tabs.active",
        "builtin:rexomp_tabs.worktrees",
        "builtin:rexomp_tabs.done_week",
        "builtin:masters",
        "builtin:triggers",
        "builtin:rexomp_tab.task",
        "builtin:rexomp_tab.tasks",
        "builtin:rexomp_tab.children",
        "builtin:memory.index",
        "builtin:memory.open_questions",
        "builtin:memory.recent",
        "builtin:core.health",
    ];

    /// `plugin.invalidate` and `state.changed` from the core, for as long as the band runs;
    /// reconnects with backoff.
    fn follow_core(dir: StateDir, refetch: Refetch) {
        std::thread::spawn(move || {
            let mut backoff = Duration::from_secs(2);
            loop {
                let hello = ClientHello {
                    kind: "dashboard".to_owned(),
                    version: env!("CARGO_PKG_VERSION").to_owned(),
                    pid: std::process::id(),
                    role: None,
                    block: None,
                };
                if let Some(mut link) = CoreLink::connect(&dir, hello)
                    .and_then(|link| link.subscribe(&[topic::PLUGINS, topic::STATE], None))
                {
                    backoff = Duration::from_secs(2);
                    while let Ok(message) = link.next(Duration::from_secs(60)) {
                        let Some(message) = message else { continue };
                        let Some(refetch) = refetch.get() else {
                            continue;
                        };
                        match message.method.as_deref() {
                            Some(notification::PLUGIN_INVALIDATE) => {
                                if let Some(about) = message.params::<PluginInvalidate>() {
                                    refetch(format!("plugin:{}/{}", about.plugin, about.source));
                                }
                            }
                            Some(notification::STATE_CHANGED) => {
                                for id in Self::STATE_SOURCES {
                                    refetch(id.to_owned());
                                }
                            }
                            _ => {}
                        }
                    }
                }
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        });
    }

    /// `plugin:<plugin>/<source>`, through the core when it hosts the plugin.
    fn plugin_source(&self, id: &str) -> Result<SourceData, String> {
        let (plugin, source) = id
            .strip_prefix("plugin:")
            .and_then(|rest| rest.split_once('/'))
            .ok_or_else(|| format!("bad source {id}: plugin:<plugin>/<source>"))?;
        let params = json!({ "view": self.view, "slug": self.slug });
        let value = self
            .plugins_now()
            .fetch(plugin, source, params)
            .map_err(|e| e.to_string())?;
        SourceData::parse(&value.to_string(), false)
    }

    /// Actions run in the rexompTab's worktree from a Work pane, in the project root otherwise.
    fn run_cwd(&self) -> PathBuf {
        self.cwd(if self.slug.is_some() {
            "worktree"
        } else {
            "root"
        })
    }

    /// The state without memory, read once per fetch round while the state files stay.
    fn state(&self) -> Result<Arc<State>, String> {
        self.states.get((), StateFiles::stamps(&self.dir), || {
            Overlay::read_state(&self.dir, &Kit)
                .map(|o| Arc::new(o.state))
                .map_err(|e| e.to_string())
        })
    }

    fn full_state(&self) -> Result<Arc<State>, String> {
        self.full_states.get((), StateFiles::stamps(&self.dir), || {
            Overlay::read(&self.dir, &Kit)
                .map(|o| Arc::new(o.state))
                .map_err(|e| e.to_string())
        })
    }

    fn agent_status(&self) -> Arc<Value> {
        let Ok(status) = self.agents.get((), (), || {
            Ok::<_, std::convert::Infallible>(Arc::new(
                Core::agent_status(&self.dir).unwrap_or(Value::Null),
            ))
        });
        status
    }

    fn rexomp_tab(&self) -> Result<RexompTab, String> {
        let slug = self
            .slug
            .as_deref()
            .ok_or("no rexompTab: run the Work pane with --slug")?;
        self.state()?
            .rexomp_tabs
            .iter()
            .find(|w| w.slug == slug)
            .cloned()
            .ok_or_else(|| format!("no rexompTab {slug}"))
    }

    fn worktree_entries(&self) -> Vec<WorktreeEntry> {
        self.git(&self.root, &["worktree", "list", "--porcelain"])
            .map(|out| Parse::worktrees(&out))
            .unwrap_or_default()
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> Result<String, String> {
        let out = System
            .run(&Cmd::git(self.git_deadline).cwd(cwd).args(args))
            .map_err(|e| e.to_string())?;
        if out.success() {
            Ok(out.stdout)
        } else {
            Err(out.stderr.trim().to_owned())
        }
    }

    fn triggers(listing: Listing) -> SourceData {
        let triggers = listing.triggers.into_iter().flat_map(|listed| {
            let record = json!({
                "id": listed.id,
                "source": listed.source,
                "action": listed.action,
                "every": listed.every,
                "file": listed.file,
                "last_run": listed.last_run_ms,
                "next_run": listed.next_run_ms,
                "error": listed.last_error,
                "seen": listed.seen,
                "fired": listed.fired,
            });
            std::iter::once(record).chain(listed.events.into_iter().map(|event| {
                json!({
                    "event_at": event.at_ms,
                    "event_title": event.title,
                    "event_target": event.target,
                })
            }))
        });
        let errors = listing.errors.into_iter().map(|broken| {
            json!({
                "id": broken.id,
                "file": broken.file,
                "error": broken.error,
            })
        });
        Self::records(triggers.chain(errors).collect())
    }

    fn setup_new(seen: Option<&str>, upgraded: &[String]) -> SourceData {
        seen.map_or_else(SourceData::default, |seen| {
            let features = rexomp_tui::onboarding::get_new_features(
                seen,
                env!("CARGO_PKG_VERSION"),
                &super::onboard::get_key_pairs(),
            );
            let count = |kind: &str| {
                features
                    .iter()
                    .filter(|feature| feature.kind == kind)
                    .count()
            };
            let meta = json!({
                "seen": seen,
                "settings": count("setting"),
                "templates": count("template"),
            });
            let items = features
                .into_iter()
                .map(|feature| {
                    json!({
                        "group": if feature.kind == "setting" { "Settings" } else { "Templates" },
                        "name": feature.name,
                        "since": feature.since,
                        "description": feature.description,
                    })
                })
                .chain(upgraded.iter().map(|name| {
                    json!({
                        "group": "Upgraded templates",
                        "name": name,
                        "since": env!("CARGO_PKG_VERSION"),
                        "description": "Merged into your panel; `rexomp dashboard undo` restores the previous one",
                    })
                }))
                .collect::<Vec<_>>();
            SourceData {
                meta: Self::meta(meta).meta,
                ..Self::records(items)
            }
        })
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

    fn system_stats(&self) -> Result<SourceData, String> {
        let mut system = self
            .system
            .as_ref()
            .ok_or("system stats are unavailable on this machine")?
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        system.refresh_cpu_usage();
        system.refresh_memory();
        let home = std::env::home_dir().unwrap_or_default();
        let disks = sysinfo::Disks::new_with_refreshed_list().map_err(|e| e.to_string())?;
        let ssd = disks
            .iter()
            .filter(|disk| home.starts_with(disk.mount_point()))
            .max_by_key(|disk| disk.mount_point().as_os_str().len())
            .map_or(0, |disk| {
                Self::to_percent(
                    disk.total_space().saturating_sub(disk.available_space()),
                    disk.total_space(),
                )
            });
        let fields = json!({
            "cpu": system.global_cpu_usage() as u64,
            "ram": Self::to_percent(system.used_memory(), system.total_memory()),
            "ssd": ssd,
        });
        Ok(SourceData {
            items: Self::records(vec![fields.clone()]).items,
            ..Self::meta(fields)
        })
    }

    fn to_percent(used: u64, total: u64) -> u64 {
        used.saturating_mul(100).checked_div(total).unwrap_or(0)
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

    fn get_pr_number(prs: &std::collections::BTreeMap<String, String>, branch: &str) -> Value {
        prs.get(branch)
            .and_then(|s| s.split_whitespace().next())
            .map_or(Value::Null, |s| Value::String(s.to_owned()))
    }

    /// An init dir without a log is a project without an init script.
    fn read_init_state(&self, slug: &str) -> Option<&'static str> {
        let init = InitFiles::at(self.dir.path(), slug);
        init.log()
            .exists()
            .then(|| init.exit())
            .and_then(|exit| match exit {
                None => Some("init"),
                Some(0) => None,
                Some(_) => Some("init_failed"),
            })
    }

    fn rexomp_tabs_active(&self) -> Result<SourceData, String> {
        let state = self.state()?;
        let items = self
            .active_rows(&state)
            .into_iter()
            .map(|(_, row)| row)
            .collect();
        Ok(Self::records(items))
    }

    /// The active rexompTabs by creation, each child right after its parent, each with its
    /// `rexomp_tabs.active` row.
    fn active_rows<'s>(&self, state: &'s State) -> Vec<(&'s RexompTab, Value)> {
        let prs = self.prs();
        let worktrees = self.worktree_entries();
        let agents = self.agent_status();
        let now = SystemClock.millis();
        let mut rows: Vec<(&RexompTab, Value)> = state
            .rexomp_tabs
            .iter()
            .filter(|w| w.status != RexompTabStatus::Wrapped)
            .map(|w| {
                let block = w.block.clone().unwrap_or_default();
                let report = &agents["reports"][&block];
                let TabActivity { status, group, activity, closed } = self.activity(w, &agents);
                (w, json!({
                    "slug": w.slug, "name": Self::listed_name(w), "type": w.kind, "title": w.title, "branch": w.current_branch(&worktrees),
                    "parent": w.parent, "status": status, "group": group, "dot": "●",
                    "pr": Self::get_pr_number(&prs, w.current_branch(&worktrees)),
                    "pr_state": Self::pr_state(&prs, w.current_branch(&worktrees)),
                    "tab": if closed { "closed" } else { "open" },
                    "age": now.saturating_sub(w.created_at) / 1000,
                    "model": w.model.clone().or_else(|| {
                        report["transcript"].as_str().or(w.omp_session_file.as_deref()).and_then(|path| self.transcript_model(path))
                    }),
                    "activity": activity,
                    "rexomp_tab": Self::jump_target(w),
                    "block": block,
                    "created_at": w.created_at,
                }))
            })
            .collect();
        rows.sort_by_key(|(w, _)| w.created_at);
        Self::nest(rows)
    }

    /// A rexompTab's status, its group on the master dashboard and what its agent does.
    fn activity(&self, w: &RexompTab, agents: &Value) -> TabActivity {
        let block = w.block.as_deref().unwrap_or_default();
        let report = &agents["reports"][block];
        let agent = report["state"].as_str().unwrap_or_default();
        let removing = w.wrap.is_some();
        let closed = Self::tab_closed(w);
        let status = if removing {
            "removing"
        } else if let Some(init) = self.read_init_state(&w.slug) {
            init
        } else {
            Core::get_agent_state(agents, block)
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
        let activity = if removing {
            "removing…".to_owned()
        } else if status == "waiting" {
            "Waits for your answer".to_owned()
        } else {
            report["activity"]
                .as_str()
                .filter(|a| !a.is_empty())
                .unwrap_or(if agent == "idle" { "Idle" } else { "" })
                .to_owned()
        };
        TabActivity {
            status,
            group,
            activity,
            closed,
        }
    }

    /// Each child row right after its parent's when the list holds the parent, in the parent's
    /// group so grouping keeps them together; the other rows keep their order.
    fn nest(rows: Vec<(&RexompTab, Value)>) -> Vec<(&RexompTab, Value)> {
        let listed: std::collections::HashSet<&str> =
            rows.iter().map(|(w, _)| w.slug.as_str()).collect();
        let (mut children, top): (Vec<_>, Vec<_>) = rows.into_iter().partition(|(w, _)| {
            w.parent
                .as_deref()
                .is_some_and(|parent| listed.contains(parent))
        });
        let mut nested = Vec::with_capacity(top.len() + children.len());
        for (parent, row) in top {
            let group = row.get("group").cloned();
            nested.push((parent, row));
            for (child, mut row) in children.extract_if(.., |(w, _)| {
                w.parent.as_deref() == Some(parent.slug.as_str())
            }) {
                if let (Some(group), Some(fields)) = (&group, row.as_object_mut()) {
                    fields.insert("group".to_owned(), group.clone());
                }
                nested.push((child, row));
            }
        }
        nested
    }

    /// The `session|window` a row's jump selects.
    fn jump_target(w: &RexompTab) -> String {
        format!(
            "{}|{}",
            w.rex_session.as_deref().unwrap_or_default(),
            w.window.as_deref().unwrap_or_default()
        )
    }

    fn tab_closed(w: &RexompTab) -> bool {
        w.tab.as_deref() == Some("closed") || w.block.is_none()
    }

    fn rexomp_tabs_worktrees(&self) -> Result<SourceData, String> {
        let state = self.state()?;
        let status = self.agent_status();
        let items = self
            .active_rows(&state)
            .into_iter()
            .map(|(w, mut row)| {
                let report = &status["reports"][w.block.as_deref().unwrap_or_default()];
                if let (Value::Object(extra), Some(row)) =
                    (self.worktree_stats(w, report, &row), row.as_object_mut())
                {
                    row.extend(extra);
                }
                row
            })
            .collect();
        Ok(Self::records(items))
    }

    fn worktree_stats(&self, rexomp_tab: &RexompTab, report: &Value, row: &Value) -> Value {
        let cwd = Path::new(&rexomp_tab.worktree);
        let base = &rexomp_tab.base;
        let (stat, behind) = self
            .git(cwd, &["rev-parse", "HEAD", base])
            .and_then(|heads| {
                self.stats
                    .get(cwd.to_owned(), format!("{base}\n{heads}"), || {
                        let stat = self
                            .git(cwd, &["merge-base", "HEAD", base])
                            .and_then(|fork| self.git(cwd, &["diff", "--shortstat", fork.trim()]))
                            .unwrap_or_default();
                        Ok(Arc::new((stat, self.behind(cwd, base))))
                    })
            })
            .map_or_else(|_| (String::new(), 0), |stats| (*stats).clone());
        let usage = report["transcript"]
            .as_str()
            .or(rexomp_tab.omp_session_file.as_deref())
            .and_then(|path| self.usage_of(Path::new(path)))
            .map(|(tokens, cost)| Self::usage_text(tokens, cost));
        let task = (row.get("status").and_then(Value::as_str) == Some("working"))
            .then(|| {
                let mut todo = Vec::new();
                Self::tasks(&report["todo"], None, &mut todo);
                todo.into_iter()
                    .find(|item| matches!(item["status"].as_str(), Some("in_progress" | "current")))
                    .and_then(|item| item["content"].as_str().map(str::to_owned))
            })
            .flatten();
        let parts: Vec<(&str, &str)> = stat
            .trim()
            .split(", ")
            .filter_map(|part| part.split_once(' '))
            .collect();
        let count = |kind: &str| {
            parts
                .iter()
                .find(|(_, label)| label.starts_with(kind))
                .and_then(|(n, _)| n.parse::<u64>().ok())
                .unwrap_or(0)
        };
        let files = parts
            .first()
            .map(|(n, label)| format!("{n} {}", label.split(' ').next().unwrap_or("files")));
        json!({
            "task": task, "usage": usage, "behind": behind,
            "files": files, "added": files.as_ref().map(|_| count("insertion")),
            "deleted": files.as_ref().map(|_| count("deletion")),
            "worktree": rexomp_tab.worktree, "base": rexomp_tab.base,
        })
    }

    fn rexomp_tabs_done(&self) -> Result<SourceData, String> {
        let state = self.state()?;
        let prs = self.prs();
        let worktrees = self.worktree_entries();
        let monday = Self::week_start();
        let mut rows: Vec<(&RexompTab, Value)> = state
            .rexomp_tabs
            .iter()
            .filter(|w| w.status == RexompTabStatus::Wrapped && w.wrapped_at.is_some_and(|at| at >= monday))
            .map(|w| {
                let wrapped = w.wrapped_at.unwrap_or(w.created_at);
                (w, json!({
                    "slug": w.slug, "name": Self::listed_name(w), "type": w.kind, "title": w.title, "branch": w.current_branch(&worktrees),
                    "parent": w.parent, "status": "wrapped", "dot": "●", "pr": Self::get_pr_number(&prs, w.current_branch(&worktrees)), "pr_state": Self::pr_state(&prs, w.current_branch(&worktrees)),
                    // Wrap closes the tab.
                    "tab": "closed",
                    "result": w.result.clone(),
                    "age": wrapped.saturating_sub(w.created_at) / 1000,
                    "model": w.model.clone().or_else(|| w.omp_session_file.as_deref().and_then(|path| self.transcript_model(path))),
                    "wrapped_at": wrapped,
                    "rexomp_tab": Self::jump_target(w),
                }))
            })
            .collect();
        rows.sort_by_key(|(w, _)| std::cmp::Reverse(w.wrapped_at));
        let items = Self::nest(rows).into_iter().map(|(_, row)| row).collect();
        Ok(Self::records(items))
    }

    /// The model of the last assistant message (else the last `model_change`) in the tail of the
    /// agent's transcript, as eclips reads it.
    fn transcript_model(&self, path: &str) -> Option<String> {
        let (assistant, change) = self.models.scan(Path::new(path), |seen, line| {
            if !line.contains("model") {
                return;
            }
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                return;
            };
            if entry["message"]["role"] == "assistant"
                && let Some(model) = entry["message"]["model"].as_str()
            {
                seen.0 = Some(model.to_owned());
            } else if entry["type"] == "model_change"
                && let Some(model) = entry["model"].as_str()
            {
                seen.1 = Some(model.to_owned());
            }
        })?;
        assistant.or(change)
    }

    /// eclips' row name: `[Type] Title`, else the slug.
    fn name(rexomp_tab: &RexompTab) -> String {
        if rexomp_tab.kind.is_empty() {
            rexomp_tab.slug.clone()
        } else {
            format!("[{}] {}", rexomp_tab.kind, rexomp_tab.title)
        }
    }

    /// The name in the master's lists: a child's is `↳ [Type] Title`.
    fn listed_name(rexomp_tab: &RexompTab) -> String {
        match rexomp_tab.parent {
            Some(_) => format!("↳ {}", Self::name(rexomp_tab)),
            None => Self::name(rexomp_tab),
        }
    }

    /// The rexompTab's children, active and wrapped this week, with their last report.
    fn rexomp_tab_children(&self) -> Result<SourceData, String> {
        let slug = self
            .slug
            .as_deref()
            .ok_or("no rexompTab: run the Work pane with --slug")?;
        let state = self.state()?;
        let monday = Self::week_start();
        let children: Vec<&RexompTab> = state
            .children(slug)
            .filter(|w| {
                w.status != RexompTabStatus::Wrapped || w.wrapped_at.is_some_and(|at| at >= monday)
            })
            .collect();
        if children.is_empty() {
            return Ok(SourceData::default());
        }
        let prs = self.prs();
        let worktrees = self.worktree_entries();
        let agents = self.agent_status();
        let slugs: Vec<&str> = children.iter().map(|w| w.slug.as_str()).collect();
        let mut reports = InboxTarget::Tab(slug.to_owned())
            .root(&self.dir)
            .map(|root| Self::last_reports(&root, &slugs))
            .unwrap_or_default();
        let items = children
            .iter()
            .map(|w| {
                let (status, closed) = if w.status == RexompTabStatus::Wrapped {
                    ("wrapped", true)
                } else {
                    let activity = self.activity(w, &agents);
                    (activity.status, activity.closed)
                };
                json!({
                    "slug": w.slug, "name": Self::name(w), "branch": w.current_branch(&worktrees),
                    "pr": Self::get_pr_number(&prs, w.current_branch(&worktrees)),
                    "pr_state": Self::pr_state(&prs, w.current_branch(&worktrees)),
                    "status": status, "dot": "●", "report": reports.remove(&w.slug),
                    "tab": if closed { "closed" } else { "open" },
                    "rexomp_tab": Self::jump_target(w),
                    "created_at": w.created_at,
                })
            })
            .collect();
        Ok(Self::records(items))
    }

    /// Inbox messages read at most per fetch to find the children's last reports.
    const REPORT_SCAN: usize = 200;

    /// The newest `report` of each child in its parent's inbox (`new`, `claimed`, `held`, `done`),
    /// on one line: the newest messages first, until every child has one.
    fn last_reports(root: &Path, children: &[&str]) -> HashMap<String, String> {
        let owners = ["claimed", "held"].into_iter().flat_map(|kind| {
            fs::read_dir(root.join(kind))
                .into_iter()
                .flatten()
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        });
        let mut files: Vec<PathBuf> = [root.join("new"), root.join("done")]
            .into_iter()
            .chain(owners)
            .flat_map(|dir| {
                fs::read_dir(dir)
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            })
            .filter(|path| path.extension().is_some_and(|e| e == "json"))
            .collect();
        // Message ids are time-ordered.
        files.sort_unstable_by(|a, b| b.file_name().cmp(&a.file_name()));
        let mut reports = HashMap::new();
        for path in files.iter().take(Self::REPORT_SCAN) {
            if reports.len() == children.len() {
                break;
            }
            let Some(message) = fs::read_to_string(path)
                .ok()
                .and_then(|text| serde_json::from_str::<InboxMessage>(&text).ok())
            else {
                continue;
            };
            if message.kind == MessageKind::Report && children.contains(&message.from.as_str()) {
                reports.entry(message.from).or_insert_with(|| {
                    message
                        .text
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                });
            }
        }
        reports
    }

    /// Pings a master holds for its next message (`inbox/held/<block>/`, `inbox.on_open`).
    fn held(dir: &StateDir) -> Vec<PathBuf> {
        let held = dir.path().join("inbox").join("held");
        fs::read_dir(held)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .flat_map(|master| {
                fs::read_dir(master.path())
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
            })
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "json"))
            .collect()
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

    /// The rexompTab's task (its brief, one line), and what the Work pane's buttons need.
    fn rexomp_tab_task(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let brief = self
            .full_state()?
            .memory
            .get(&TabFiles::brief(&rexomp_tab))
            .cloned()
            .unwrap_or_default();
        let task = brief
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .collect::<Vec<_>>()
            .join(" ");
        let (editor_label, editor_kind, editor_ready) = match &self.editor {
            Ok(editor) => (
                format!("Open in {}", editor.name),
                editor.kind.clone(),
                true,
            ),
            Err(_) => ("Set editor.command".to_owned(), "editor".to_owned(), false),
        };
        let mut data = Self::meta(json!({
            "kind": format!("[{}]", rexomp_tab.kind), "title": rexomp_tab.title, "branch": rexomp_tab.current_branch(&self.worktree_entries()),
            "slug": rexomp_tab.slug, "block": rexomp_tab.block, "worktree": rexomp_tab.worktree,
            "base": rexomp_tab.base, "editor_label": editor_label, "editor_kind": editor_kind,
            "review_kind": if super::review::find_dinoculus().is_some() { "review" } else { editor_kind.as_str() },
            "editor_ready": editor_ready, "editor_problem": self.editor.as_ref().err(),
            "init_failed": self.read_init_state(&rexomp_tab.slug) == Some("init_failed"),
            "issue_url": rexomp_tab.links.first().map(|link| &link.url),
        }));
        if !task.is_empty() {
            data.items.push(
                json!({"line": task})
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            );
        }
        Ok(data)
    }

    /// The agent's `todo` list (its report, else the transcript's last `todo` result), with its
    /// completed/total count.
    fn todo(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let block = rexomp_tab.block.clone().unwrap_or_default();
        let status = self.agent_status();
        let report = &status["reports"][&block];
        let transcript = report["transcript"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| rexomp_tab.omp_session_file.clone());
        let mut todo = report["todo"].clone();
        if todo.is_null()
            && let Some(path) = &transcript
        {
            todo = self.transcript_todo(path).unwrap_or(Value::Null);
        }
        let mut items = Vec::new();
        Self::tasks(&todo, None, &mut items);
        let total = items.len();
        let done = items
            .iter()
            .filter(|item| item["status"] == "completed")
            .count();
        let mut data = Self::records(items);
        if total > 0 {
            data.meta.insert(
                "progress".to_owned(),
                Value::String(format!("{done}/{total}")),
            );
        }
        Ok(data)
    }

    fn transcript_todo(&self, path: &str) -> Option<Value> {
        self.todos
            .scan(Path::new(path), |seen, line| {
                if !line.contains("todo") {
                    return;
                }
                let Ok(entry) = serde_json::from_str::<Value>(line) else {
                    return;
                };
                let message = &entry["message"];
                if message["role"] == "toolResult"
                    && message["toolName"] == "todo"
                    && !message["details"].is_null()
                {
                    *seen = Some(message["details"].clone());
                }
            })
            .flatten()
    }

    /// Tokens and dollars of a transcript and its subagents' (`<session>/*.jsonl`), read
    /// incrementally.
    fn usage_of(&self, main: &Path) -> Option<(u64, f64)> {
        let subagents = fs::read_dir(main.with_extension(""))
            .into_iter()
            .flatten()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|e| e == "jsonl"));
        let (tokens, cost) = std::iter::once(main.to_path_buf())
            .chain(subagents)
            .filter_map(|path| {
                self.usage.scan(&path, |seen, line| {
                    if !line.contains("usage") {
                        return;
                    }
                    let Ok(line) = serde_json::from_str::<Value>(line) else {
                        return;
                    };
                    let usage = if line["usage"].is_object() {
                        &line["usage"]
                    } else {
                        &line["message"]["usage"]
                    };
                    seen.0 += usage["totalTokens"].as_u64().unwrap_or(0);
                    seen.1 += usage["cost"]["total"].as_f64().unwrap_or(0.0);
                })
            })
            .fold((0u64, 0f64), |(tokens, cost), seen| {
                (tokens + seen.0, cost + seen.1)
            });
        (tokens > 0).then_some((tokens, cost))
    }

    fn usage_text(tokens: u64, cost: f64) -> String {
        let tokens = match tokens {
            t if t >= 1_000_000 => format!("{:.1}M", t as f64 / 1_000_000.0),
            t if t >= 1_000 => format!("{:.1}k", t as f64 / 1_000.0),
            t => t.to_string(),
        };
        format!("{tokens} tokens · ${cost:.2}")
    }

    fn tasks(value: &Value, list: Option<&str>, out: &mut Vec<Value>) {
        // omp's todo details: the phases hold the list; `completedTasks` only repeats a delta.
        if let Some(phases) = value.get("phases") {
            let tasks: Vec<Value> = phases
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|phase| phase["tasks"].as_array().cloned().unwrap_or_default())
                .collect();
            return Self::tasks(&Value::Array(tasks), list, out);
        }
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
                    "completed" => "✔",
                    "in_progress" | "current" => "▶",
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

    /// `git status --porcelain=v2 --branch` of a worktree, run once for `git.status` and
    /// `rexomp_tab.upstream`.
    fn worktree_status(&self, worktree: &str) -> Result<Arc<str>, String> {
        let tag = Project::git_dir(Path::new(worktree)).map_or([None, None], |git_dir| {
            ["index", "HEAD"].map(|name| {
                fs::metadata(git_dir.join(name))
                    .and_then(|metadata| metadata.modified())
                    .ok()
            })
        });
        self.statuses.get(PathBuf::from(worktree), tag, || {
            self.git(
                Path::new(worktree),
                &["status", "--porcelain=v2", "--branch"],
            )
            .map(Arc::from)
        })
    }

    /// A `--porcelain=v2` entry as `(X, Y, path)` with v1's codes: ` ` unchanged, `?` untracked,
    /// and `orig -> path` for a rename.
    fn status_entry(line: &str) -> Option<(char, char, String)> {
        let (kind, rest) = line.split_once(' ')?;
        let count = match kind {
            "?" => return Some(('?', '?', rest.to_owned())),
            "1" => 8,
            "2" => 9,
            "u" => 10,
            _ => return None,
        };
        let fields: Vec<&str> = rest.splitn(count, ' ').collect();
        let (Some(code), Some(path), true) = (fields.first(), fields.last(), fields.len() == count)
        else {
            return None;
        };
        let path = match path.split_once('\t') {
            Some((path, orig)) if kind == "2" => format!("{orig} -> {path}"),
            _ => (*path).to_owned(),
        };
        let mut code = code.chars().map(|c| if c == '.' { ' ' } else { c });
        Some((code.next()?, code.next()?, path))
    }

    /// rexomp 0.x's In progress: staged, not staged and untracked files under their headings.
    fn git_status(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let out = self.worktree_status(&rexomp_tab.worktree)?;
        let (mut staged, mut unstaged, mut untracked) = (Vec::new(), Vec::new(), Vec::new());
        for (x, y, path) in out.lines().filter_map(Self::status_entry) {
            if x == '?' {
                untracked.push(('?', path));
                continue;
            }
            if x != ' ' {
                staged.push((x, path.clone()));
            }
            if y != ' ' {
                unstaged.push((y, path));
            }
        }
        let mut items = Vec::new();
        for (group, title, files) in [
            ("staged", "Staged", staged),
            ("unstaged", "Not staged", unstaged),
            ("untracked", "Untracked", untracked),
        ] {
            if files.is_empty() {
                continue;
            }
            items.push(json!({"kind": "heading", "text": format!(" {title}")}));
            for (code, path) in files {
                items.push(json!({
                    "kind": group, "text": format!("   {code} {path}"), "path": path,
                    "file": Path::new(&rexomp_tab.worktree).join(&path),
                }));
            }
        }
        Ok(Self::records(items))
    }

    /// Commits since the fork with their diffstat, and how far the base moved on (Rebase).
    fn git_commits(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let branch = self.branch(&rexomp_tab.worktree, &rexomp_tab.base)?;
        let items: Vec<Value> = branch
            .log
            .lines()
            .map(|line| json!({"line": line}))
            .collect();
        let mut data = Self::records(items);
        let count = data.items.len();
        data.meta = json!({
            "count": count, "stat": branch.stat.trim(), "behind": branch.behind, "base": rexomp_tab.base,
        })
        .as_object()
        .cloned()
        .unwrap_or_default();
        Ok(data)
    }

    /// [`Branch`] of a worktree, computed again only when HEAD or the base moved.
    fn branch(&self, worktree: &str, base: &str) -> Result<Arc<Branch>, String> {
        let cwd = Path::new(worktree);
        let heads = self.git(cwd, &["rev-parse", "HEAD", base])?;
        self.branches
            .get(PathBuf::from(worktree), format!("{base}\n{heads}"), || {
                let log = self.git(cwd, &["log", "--oneline", &format!("{base}..HEAD")])?;
                let stat = self
                    .git(cwd, &["diff", "--shortstat", &format!("{base}...HEAD")])
                    .unwrap_or_default();
                Ok(Arc::new(Branch {
                    log,
                    stat,
                    behind: self.behind(cwd, base),
                }))
            })
    }

    /// Commits on `base` that HEAD lacks.
    fn behind(&self, cwd: &Path, base: &str) -> u64 {
        self.git(cwd, &["rev-list", "--count", &format!("HEAD..{base}")])
            .ok()
            .and_then(|n| n.trim().parse::<u64>().ok())
            .unwrap_or(0)
    }

    /// `<branch> → <upstream> ↑a ↓b`, from `git status --branch`.
    fn upstream(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let out = self.worktree_status(&rexomp_tab.worktree)?;
        let mut meta =
            json!({"branch": rexomp_tab.branch, "upstream": null, "ahead": 0, "behind": 0});
        for line in out.lines() {
            if let Some(head) = line.strip_prefix("# branch.head ") {
                meta["branch"] = json!(head);
            } else if let Some(upstream) = line.strip_prefix("# branch.upstream ") {
                meta["upstream"] = json!(upstream);
            } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
                let mut parts = ab.split_whitespace();
                let num = |p: Option<&str>| {
                    p.and_then(|p| p.get(1..))
                        .and_then(|p| p.parse::<u64>().ok())
                        .unwrap_or(0)
                };
                meta["ahead"] = json!(num(parts.next()));
                meta["behind"] = json!(num(parts.next()));
            }
        }
        Ok(Self::meta(meta))
    }

    /// The rexompTab's PR (rexomp 0.x summary with CI checks) and its unresolved review threads.
    fn rexomp_tab_pr(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let cwd = Path::new(&rexomp_tab.worktree);
        let out = System
            .run(&Cmd::new("gh", self.gh_deadline).cwd(cwd).args([
                "pr",
                "view",
                rexomp_tab.current_branch(&self.worktree_entries()),
                "--json",
                "number,url,state,isDraft,reviewDecision,statusCheckRollup,title",
            ]))
            .map_err(|e| e.to_string())?;
        if !out.success() {
            if out.stderr.contains("no pull requests found") {
                return Ok(Self::meta(json!({"checked": true, "badge": "no PR"})));
            }
            return Err(format!("gh pr view: {}", out.stderr.trim()));
        }
        let pr: Value = serde_json::from_str(&out.stdout).map_err(|e| e.to_string())?;
        let number = pr["number"].as_u64().unwrap_or(0);
        let state = pr["state"].as_str().unwrap_or_default().to_lowercase();
        let results: Vec<String> = pr["statusCheckRollup"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| {
                c["conclusion"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or(c["state"].as_str())
                    .unwrap_or("")
                    .to_owned()
            })
            .collect();
        let failed = |r: &String| {
            matches!(
                r.as_str(),
                "FAILURE" | "ERROR" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED"
            )
        };
        let checks = if results.is_empty() {
            None
        } else if results.iter().any(failed) {
            Some("checks ✖")
        } else if results
            .iter()
            .all(|r| matches!(r.as_str(), "SUCCESS" | "NEUTRAL" | "SKIPPED"))
        {
            Some("checks ✔")
        } else {
            Some("checks …")
        };
        let review = pr["reviewDecision"]
            .as_str()
            .filter(|d| !d.is_empty())
            .map(|d| format!("review: {}", d.to_lowercase().replace('_', " ")));
        let summary = [
            Some(format!("PR #{number} {state}")),
            pr["isDraft"]
                .as_bool()
                .unwrap_or(false)
                .then(|| "draft".to_owned()),
            review,
            checks.map(str::to_owned),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let feedbacks = self.fetch_feedbacks(cwd, number);
        let (threads, comments, review_message) = Self::build_review(&feedbacks);
        let rows = Self::build_feedbacks(&feedbacks, &rexomp_tab.worktree, jiff::Timestamp::now());
        let open = rows
            .iter()
            .filter(|r| r["tone"] == "open" || r["tone"] == "blocking")
            .count();
        let total = rows.len();
        Ok(SourceData {
            meta: Self::meta(json!({
                "checked": true, "number": number, "url": pr["url"], "title": pr["title"], "state": state,
                "summary": summary, "checks": checks, "badge": summary,
                "threads": threads, "comments": comments, "review_message": review_message,
                "feedbacks_open": open, "feedbacks_total": total,
            }))
            .meta,
            ..Self::records(rows)
        })
    }

    fn build_review(feedbacks: &Value) -> (usize, usize, Option<String>) {
        let viewer = feedbacks["viewer"].as_str().unwrap_or_default();
        let threads: Vec<(String, Vec<String>)> = feedbacks["threads"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| matches!(Self::classify_thread(t, viewer).1, "open" | "blocking"))
            .map(|t| {
                let comments = Self::get_comments(t)
                    .iter()
                    .filter_map(|c| c["body"].as_str().map(str::to_owned))
                    .collect();
                (Self::get_place(t), comments)
            })
            .collect();
        let comments = threads.iter().map(|t| t.1.len()).sum();
        let review_message = (!threads.is_empty()).then(|| {
            let text = threads
                .iter()
                .flat_map(|(place, comments)| {
                    comments
                        .iter()
                        .map(move |c| format!("{place}: {}", Self::collapse_whitespace(c)))
                })
                .collect::<Vec<_>>()
                .join(" · ");
            format!("Fix these unresolved review comments on the pull request: {text}")
        });
        (threads.len(), comments, review_message)
    }

    fn fetch_feedbacks(&self, cwd: &Path, number: u64) -> Value {
        const QUERY: &str = "query($owner: String!, $name: String!, $number: Int!) { viewer { login } repository(owner: $owner, name: $name) { pullRequest(number: $number) { reviewThreads(first: 100) { nodes { isResolved isOutdated path line comments(first: 100) { nodes { author { login } body createdAt url pullRequestReview { state } } } } } reviews(first: 100) { nodes { author { login } body state createdAt url } } } } }";
        const JQ: &str = "{viewer: .data.viewer.login, threads: .data.repository.pullRequest.reviewThreads.nodes, reviews: .data.repository.pullRequest.reviews.nodes}";
        let number = format!("number={number}");
        let query = format!("query={QUERY}");
        let Ok(out) = System.run(&Cmd::new("gh", self.gh_deadline).cwd(cwd).args([
            "api",
            "graphql",
            "-F",
            "owner={owner}",
            "-F",
            "name={repo}",
            "-F",
            &number,
            "-f",
            &query,
            "--jq",
            JQ,
        ])) else {
            return Value::Null;
        };
        serde_json::from_str(&out.stdout).unwrap_or_default()
    }

    fn get_comments(thread: &Value) -> &[Value] {
        thread["comments"]["nodes"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn get_place(thread: &Value) -> String {
        let path = thread["path"].as_str().unwrap_or_default();
        thread["line"]
            .as_u64()
            .map_or_else(|| path.to_owned(), |line| format!("{path}:{line}"))
    }

    fn get_login(node: &Value) -> String {
        format!("@{}", node["author"]["login"].as_str().unwrap_or_default())
    }

    fn collapse_whitespace(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn parse_pullpo_badge(body: &str) -> Option<(&str, Option<&str>, &str)> {
        const LABELS: [&str; 8] = [
            "praise",
            "nitpick",
            "suggestion",
            "todo",
            "issue",
            "question",
            "thought",
            "chore",
        ];
        const DECORATIONS: [&str; 3] = ["non-blocking", "blocking", "if-minor"];
        let (inner, after) = body
            .trim_start()
            .strip_prefix("[![")?
            .split_once("](https://img.shields.io/badge/")?;
        let (_, after) = after.split_once(")](https://pullpo.io/cc?")?;
        let (_, rest) = after.split_once(')')?;
        let (label, decoration) = inner
            .strip_suffix(')')
            .and_then(|i| i.split_once('('))
            .map_or((inner, None), |(label, decoration)| {
                (label, Some(decoration))
            });
        (LABELS.contains(&label) && decoration.is_none_or(|d| DECORATIONS.contains(&d)))
            .then_some((label, decoration, rest))
    }

    fn classify_thread(thread: &Value, viewer: &str) -> (&'static str, &'static str) {
        let comments = Self::get_comments(thread);
        let blocking = || {
            comments
                .first()
                .is_some_and(|c| c["pullRequestReview"]["state"] == "CHANGES_REQUESTED")
                || comments.iter().any(|c| {
                    Self::parse_pullpo_badge(c["body"].as_str().unwrap_or_default())
                        .is_some_and(|(_, decoration, _)| decoration == Some("blocking"))
                })
        };
        let answered = comments
            .last()
            .is_some_and(|c| c["author"]["login"].as_str() == Some(viewer));
        if thread["isResolved"] == true {
            ("resolved", "resolved")
        } else if thread["isOutdated"] == true {
            ("outdated", "outdated")
        } else if blocking() {
            (if answered { "answered" } else { "blocking" }, "blocking")
        } else if answered {
            ("answered", "answered")
        } else {
            ("open", "open")
        }
    }

    fn classify_review(review: &Value) -> Option<&'static str> {
        (review["state"] == "CHANGES_REQUESTED"
            && !review["body"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .is_empty())
        .then_some("blocking")
    }

    fn build_feedback(
        (status, tone): (&str, &str),
        last: &Value,
        author: &Value,
        place: &str,
        file: Option<String>,
        conversation: &str,
        now: jiff::Timestamp,
    ) -> Value {
        const ICONS: [(&str, &str); 5] = [
            ("open", "●"),
            ("answered", "↩"),
            ("resolved", "✓"),
            ("outdated", "◌"),
            ("blocking", "✖"),
        ];
        let icon = ICONS
            .iter()
            .find(|(s, _)| *s == status)
            .map(|(_, icon)| *icon);
        let body = last["body"].as_str().unwrap_or_default();
        let text = Self::parse_pullpo_badge(body).map_or_else(
            || Self::collapse_whitespace(body),
            |(label, _, rest)| Self::collapse_whitespace(&format!("[{label}] {rest}")),
        );
        let age = last["createdAt"]
            .as_str()
            .and_then(|at| at.parse::<jiff::Timestamp>().ok())
            .map(|at| now.as_second() - at.as_second());
        let location = if place.is_empty() {
            String::new()
        } else {
            format!(" at {place}")
        };
        let fix = format!(
            "Fix this pull request review thread {}{location}: {conversation} Prepare the fix as local uncommitted changes only: never commit, push or resolve the thread. If the comment does not apply, post instead a short, polite, factual reply on the thread with gh, ending with the line \"sent by Hercode Poirot via Rexomp\".",
            author["url"].as_str().unwrap_or_default()
        );
        json!({
            "status": status, "tone": tone, "icon": icon, "author": Self::get_login(author), "place": place,
            "file": file, "text": text, "age": age, "url": author["url"], "fix": fix,
        })
    }

    fn build_feedbacks(feedbacks: &Value, worktree: &str, now: jiff::Timestamp) -> Vec<Value> {
        const ORDER: [&str; 5] = ["blocking", "open", "answered", "outdated", "resolved"];
        let viewer = feedbacks["viewer"].as_str().unwrap_or_default();
        let threads = feedbacks["threads"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                let comments = Self::get_comments(t);
                let (first, last) = (comments.first()?, comments.last()?);
                let place = Self::get_place(t);
                let conversation = comments
                    .iter()
                    .map(|c| {
                        let body = c["body"].as_str().unwrap_or_default();
                        format!(
                            "{}: {}",
                            Self::get_login(c),
                            Self::collapse_whitespace(body)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" · ");
                Some(Self::build_feedback(
                    Self::classify_thread(t, viewer),
                    last,
                    first,
                    &place,
                    Some(format!("{worktree}/{place}")),
                    &conversation,
                    now,
                ))
            });
        let reviews = feedbacks["reviews"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let status = Self::classify_review(r)?;
                let body = r["body"].as_str().unwrap_or_default();
                let conversation = format!(
                    "{}: {}",
                    Self::get_login(r),
                    Self::collapse_whitespace(body)
                );
                Some(Self::build_feedback(
                    (status, status),
                    r,
                    r,
                    "",
                    None,
                    &conversation,
                    now,
                ))
            });
        let rows: Vec<Value> = threads.chain(reviews).collect();
        ORDER
            .iter()
            .flat_map(|tone| rows.iter().filter(|r| r["tone"] == *tone).cloned())
            .collect()
    }

    /// The worktree's tasks: Zed's (`[worktree.tasks] zed_tasks`, else the worktree's
    /// `.zed/tasks.json`) and the config's own list; `pinned` ones get 1–9 (rexomp 0.x).
    fn worktree_tasks(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let tasks = &self.tasks_config;
        // Zed's tasks come from the `zed` plugin: none when it is disabled.
        let plugins = self.plugins_now();
        let imported: Vec<Value> = if plugins.get("zed").is_ok() {
            let params = json!({ "worktree": rexomp_tab.worktree, "file": tasks.zed_tasks });
            plugins
                .fetch("zed", "tasks", params)
                .map_err(|e| e.to_string())?["items"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let name = |t: &Value| {
            t["label"]
                .as_str()
                .or(t["command"].as_str())
                .unwrap_or_default()
                .to_owned()
        };
        let own: Vec<String> = tasks.list.iter().map(name).collect();
        let (ran, idle): (Vec<Value>, Vec<Value>) = imported
            .into_iter()
            .filter(|t| !own.contains(&name(t)))
            .chain(tasks.list.iter().cloned())
            .filter(|t| t["command"].is_string())
            .map(|t| {
                let label = name(&t);
                let command = Zed::run_line(&t, &self.root, &rexomp_tab.worktree);
                let pin = tasks
                    .pinned
                    .iter()
                    .take(9)
                    .position(|p| *p == label)
                    .map(|i| i + 1);
                let term = TermDir::latest(&self.dir, &rexomp_tab.slug, &label);
                let (state, status) = match term.as_ref().and_then(TermDir::state) {
                    Some(TermState::Running) => (Some("running"), Some("running".to_owned())),
                    Some(TermState::Exited(0)) => (Some("success"), Some("done".to_owned())),
                    Some(TermState::Exited(code)) => (Some("failed"), Some(format!("exit {code}"))),
                    None => (None, None),
                };
                json!({
                    "label": label, "command": command, "pin": pin, "state": state, "status": status,
                    "term": term.map(|t| t.path().display().to_string()),
                })
            })
            .partition(|task| !task["state"].is_null());
        Ok(Self::records(ran.into_iter().chain(idle).collect()))
    }

    /// Image paths in the agent's last report (`write agent://…`), as rexomp 0.x lists them.
    fn screenshots(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let Some(path) = rexomp_tab.omp_session_file.as_deref() else {
            return Ok(SourceData::default());
        };
        fs::metadata(path).map_err(|e| e.to_string())?;
        let report = self
            .reports
            .scan(Path::new(path), |seen, line| {
                if !line.contains("agent://") {
                    return;
                }
                let Ok(entry) = serde_json::from_str::<Value>(line) else {
                    return;
                };
                let message = &entry["message"];
                if message["role"] != "assistant" {
                    return;
                }
                let written = message["content"].as_array().and_then(|content| {
                    content.iter().rev().find_map(|c| {
                        let to_agent = c["arguments"]["path"]
                            .as_str()
                            .is_some_and(|p| p.starts_with("agent://"));
                        (c["type"] == "toolCall" && c["name"] == "write" && to_agent)
                            .then(|| c["arguments"]["content"].as_str().map(str::to_owned))
                            .flatten()
                    })
                });
                if written.is_some() {
                    *seen = written;
                }
            })
            .flatten();
        let items = report
            .unwrap_or_default()
            .split_whitespace()
            .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric() && c != '/'))
            .filter(|w| {
                [".png", ".jpg", ".jpeg"]
                    .iter()
                    .any(|e| w.to_lowercase().ends_with(e))
            })
            .map(|w| {
                let name = Path::new(w)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                json!({"path": w, "name": name})
            })
            .collect();
        Ok(Self::records(items))
    }

    fn memory(&self, id: &str) -> Result<SourceData, String> {
        let state = self.full_state()?;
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
        if id.starts_with("plugin:") {
            return self.plugin_source(id);
        }
        match id {
            "rexomp_tabs.active" => self.rexomp_tabs_active(),
            "rexomp_tabs.worktrees" => self.rexomp_tabs_worktrees(),
            "rexomp_tabs.done_week" => self.rexomp_tabs_done(),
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
                let running = updates::running();
                let latest = UpdateFiles::from_env()
                    .and_then(|files| files.latest())
                    .filter(|latest| *latest > running)
                    .map(|latest| latest.to_string());
                let fields = json!({
                    "online": health.live.is_some(), "pending": health.pending, "banner": health.banner(),
                    "held": Self::held(&self.dir).len(),
                    "version": updates::VERSION, "latest": latest,
                    "restart_waiting": RestartCommand::get_waiting(&self.dir),
                });
                Ok(SourceData {
                    items: Self::records(vec![fields.clone()]).items,
                    ..Self::meta(fields)
                })
            }
            "master" => Ok(Self::meta(json!({
                "block": self.anchor.as_ref().filter(|_| self.view == "master"),
                "ask": self.ask,
            }))),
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
            "setup.new" => {
                let progress = SetupProgress::load(&self.config_home);
                Ok(Self::setup_new(
                    progress.seen.as_deref(),
                    &progress.upgraded,
                ))
            }
            "triggers" => Ok(Self::triggers(TriggerCli::listing(
                &self.config_dir,
                &self.project,
                &self.dir,
                self.state()?.session_started_at(),
            ))),
            "rexomp_tab.task" => self.rexomp_tab_task(),
            "agent.todo" => self.todo(),
            "git.status" => self.git_status(),
            "git.commits" => self.git_commits(),
            "system.stats" => self.system_stats(),
            "rexomp_tab.pr" => self.rexomp_tab_pr(),
            "rexomp_tab.tasks" => self.worktree_tasks(),
            "rexomp_tab.upstream" => self.upstream(),
            "rexomp_tab.screenshots" => self.screenshots(),
            "rexomp_tab.children" => self.rexomp_tab_children(),
            other => Err(format!("unknown built-in source {other}")),
        }
    }

    fn every(&self, id: &str) -> Duration {
        if let Some((plugin, source)) = id.strip_prefix("plugin:").and_then(|r| r.split_once('/')) {
            return self
                .lists
                .lock()
                .ok()
                .and_then(|lists| {
                    lists
                        .get(plugin)?
                        .sources
                        .iter()
                        .find(|s| s.id == source)?
                        .refresh_every
                        .as_deref()
                        .and_then(rexomp_domain::duration::parse)
                })
                .unwrap_or(PLUGIN_EVERY);
        }
        match id {
            "prs" | "rexomp_tab.pr" => Duration::from_secs(60),
            "rexomp_tabs.active" | "rexomp_tabs.done_week" | "agent.todo" | "core.health" => {
                Duration::from_secs(2)
            }
            _ => Duration::from_secs(10),
        }
    }

    fn request(&self, request: &Request) -> Result<Option<String>, String> {
        match request {
            Request::Jump(target) => {
                let (session, window) = target.split_once('|').ok_or("this row has no tab")?;
                if window.is_empty() {
                    return Err("this rexompTab has no tab: /rx-respawn it".to_owned());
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
            Request::Run { argv, pane, label } => {
                let (program, args) = argv.split_first().ok_or("empty command")?;
                let program = if program == "rexomp" {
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
                        label
                            .clone()
                            .filter(|l| !l.is_empty())
                            .unwrap_or_else(|| argv.join(" ")),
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
                    if let Some(slug) = &self.slug {
                        cmd = cmd.env("REXOMP_SLUG", slug);
                    }
                    let out = System.run(&cmd).map_err(|e| e.to_string())?;
                    return if out.success() {
                        Ok(None)
                    } else {
                        Err(out.stderr.trim().to_owned())
                    };
                }
                let cmd = self.anchor.iter().fold(
                    Cmd::new(&program, Duration::from_secs(30))
                        .args(args)
                        .cwd(self.run_cwd()),
                    |cmd, anchor| cmd.env("REXOMP_ANCHOR_BLOCK", anchor),
                );
                let out = System.run(&cmd).map_err(|e| e.to_string())?;
                let first = |text: &str| text.lines().next().unwrap_or_default().to_owned();
                if out.success() {
                    Ok(Some(first(&out.stdout)).filter(|t| !t.is_empty()))
                } else {
                    Err(first(&out.stderr))
                }
            }
            Request::SendToMaster(text) => {
                Shared::post_to_master(
                    &self.dir,
                    format!("dashboard:{}", self.view),
                    text.clone(),
                )?;
                Ok(Some("sent to the master".to_owned()))
            }
            Request::SendToAgent { block, text } => Shared::send_to_agent(
                &self.dir,
                &format!("dashboard:{}", self.view),
                self.slug.as_deref(),
                block,
                text,
            ),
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
                    Ok(Some("the dashboard agent opened in a new tab".to_owned()))
                } else {
                    Err(out.stderr.trim().to_owned())
                }
            }
            Request::OpenEditor(path) => self
                .editor
                .as_ref()
                .map_err(Clone::clone)?
                .open(
                    Path::new(path),
                    &self.run_cwd(),
                    &self.dir.logs().join("editor.log"),
                )
                .map(Some),
            Request::Quit => Ok(None),
            Request::Plugin {
                action,
                item,
                confirmed,
            } => {
                let (plugin, id) = action
                    .strip_prefix("plugin:")
                    .and_then(|rest| rest.split_once('/'))
                    .ok_or_else(|| format!("bad action {action}: plugin:<plugin>/<action>"))?;
                let consent = if *confirmed {
                    Consent::Yes
                } else {
                    Consent::Tty
                };
                let target = json!({ "item": item, "view": self.view, "slug": self.slug });
                let answer = self
                    .plugins_now()
                    .invoke(plugin, id, target, consent)
                    .map_err(|e| e.to_string())?;
                Ok(answer
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::to_owned))
            }
            Request::Refresh(_) | Request::ToggleFilter(_) | Request::StartFilter => Ok(None),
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
        if let Ok(rexomp_tab) = self.rexomp_tab() {
            env.push(("REXOMP_WORKTREE_PATH".to_owned(), rexomp_tab.worktree));
            env.push(("REXOMP_SLUG".to_owned(), rexomp_tab.slug));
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
        let get_bool = |key: &str| match rexomp_config::get(tree, &["ui", key]).map(|n| &n.value) {
            Some(rexomp_config::Value::Boolean(flag)) => Some(*flag),
            _ => None,
        };
        let get_string = |key: &str| match rexomp_config::get(tree, &["ui", key]).map(|n| &n.value)
        {
            Some(rexomp_config::Value::String(text)) => Some(text.as_str()),
            _ => None,
        };
        Theme::apply_config(get_string("color_theme"), get_string("panel_colors"));
        let (look, warning) = Look::from_config(
            style,
            get_bool("icons"),
            get_string("button_compact"),
            get_bool("button_images"),
        );
        // The loader drops a value its schema refuses: say so rather than silently use the default.
        let refused = loaded
            .diagnostics
            .iter()
            .find(|d| {
                d.severity != rexomp_config::Severity::Note
                    && [
                        "button_style",
                        "button_compact",
                        "ui.icons",
                        "button_images",
                    ]
                    .iter()
                    .any(|key| d.message.contains(key))
            })
            .map(|d| format!("{}; buttons use {}", d.message, look.style.name()));
        (look, warning.or(refused))
    }

    fn plugins(&self) -> Vec<String> {
        let enabled = rexomp_config::Sources::from_process(Some(rexomp_config::Project {
            root: self.root.clone(),
            name: self.project.clone(),
        }))
        .and_then(|sources| {
            let mut loader = self.loader.lock().ok()?;
            Some(loader.load(&sources, Duration::from_millis(500)).config)
        });
        let Some(config) = enabled else {
            return self
                .plugins
                .lock()
                .map(|p| p.enabled.clone())
                .unwrap_or_default();
        };
        let enabled = config.plugins_enabled();
        if let Ok(mut current) = self.plugins.lock()
            && current.enabled != enabled
        {
            // `plugin enable|disable`: the plugins this band runs follow the config.
            let (plugins, services) = ClientPlugins::open(
                &Where {
                    dir: &self.dir,
                    root: &self.root,
                    project: &self.project,
                    config_dir: &self.config_dir,
                    config: &config,
                },
                Arc::new(SystemClock),
            );
            self.forward(&services);
            let old = std::mem::replace(
                &mut *current,
                DashPlugins {
                    enabled: enabled.clone(),
                    plugins,
                },
            );
            std::thread::spawn(move || old.plugins.shutdown(Duration::from_secs(1)));
        }
        enabled
    }

    fn watch(&self, refetch: Box<dyn Fn(String) + Send + Sync>) {
        if self.refetch.set(refetch).is_ok() {
            Self::follow_core(self.dir.clone(), Arc::clone(&self.refetch));
        }
    }

    fn cwd(&self, kind: &str) -> PathBuf {
        match kind {
            "worktree" => self
                .rexomp_tab()
                .map_or_else(|_| self.root.clone(), |w| PathBuf::from(w.worktree)),
            "config" => self.config_dir.clone(),
            _ => self.root.clone(),
        }
    }
}

fn open_panes(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    files: &Files,
) -> Result<ExitCode, Failure> {
    let block = ctx
        .env
        .rex_block
        .clone()
        .ok_or_else(|| Failure::new(1, "run it inside a Rex pane"))?;
    let size = ctx
        .rex
        .block_size(&block)
        .map_or((80, 24), |size| (size.columns, size.rows));
    let host = DashHost::new(session, ctx, "master", None);
    let (def, _) = shell::load(
        &Self_::with_fragments(session, files.live()),
        &host.plugins(),
    );
    let cache = session
        .dir
        .path()
        .join("cache")
        .join("sources")
        .join("master");
    let specs: Vec<PaneSpec> = shell::measure_panes(
        &def,
        "master",
        &session.project,
        &cache,
        host.look().0,
        size,
    )
    .into_iter()
    .enumerate()
    .map(|(index, pane)| {
        let args: Vec<String> = ["--view", "master"]
            .into_iter()
            .map(str::to_owned)
            .chain(
                pane.panels
                    .iter()
                    .flat_map(|id| ["--panel".to_owned(), id.clone()]),
            )
            .collect();
        PaneSpec {
            anchor: block.clone(),
            kind: PaneKind::Band,
            label: format!("Rexomp: {}", pane.label),
            key: Some(format!("band-{block}-{index}-{}", pane.panels.join("+"))),
            rows: pane.rows,
            argv: Launch::dashboard_argv(ctx, &block, &args),
            cwd: ctx.root.clone(),
        }
    })
    .collect();
    LayoutExec::open_stack(ctx, &block, &specs)?;
    Ok(ExitCode::SUCCESS)
}

/// A band right of the caller running `dashboard run --staging`, keyed by the caller's block:
/// the one already open is closed first, so the new view replaces it.
fn show(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    view: &str,
    slug: Option<String>,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    let block = std::env::var("REXOMP_ANCHOR_BLOCK")
        .ok()
        .filter(|block| !block.is_empty())
        .or_else(|| ctx.env.rex_block.clone())
        .ok_or_else(|| Failure::new(1, "run it inside a Rex pane (no REX_BLOCK)"))?;
    let mut args = vec!["--view".to_owned(), view.to_owned(), "--staging".to_owned()];
    let label = if view == "rexomp_tab" {
        let slug = slug
            .or_else(|| Self_::default_slug(session))
            .ok_or_else(|| Failure::new(1, "no rexompTab to show: pass --slug"))?;
        let label = format!("Preview: Work pane of {slug}");
        args.extend(["--slug".to_owned(), slug]);
        label
    } else {
        "Preview: dashboard".to_owned()
    };
    let key = format!("preview-{block}");
    for pane in ctx.state()?.panes.iter().filter(|p| {
        p.anchor == block && p.kind == PaneKind::Band && p.key.as_deref() == Some(key.as_str())
    }) {
        let _ = ctx.rex.block_close(&pane.block);
    }
    let spec = PaneSpec {
        anchor: block.clone(),
        kind: PaneKind::Band,
        label,
        key: Some(key),
        rows: None,
        argv: Launch::dashboard_argv(ctx, &block, &args),
        cwd: ctx.root.clone(),
    };
    LayoutExec::open(ctx, &spec)?;
    console.out("the preview opened on the right: the staged definition, reloaded on every write");
    Ok(ExitCode::SUCCESS)
}

fn build_tab_link(session: &Session, ctx: &rexomp_client::lifecycle::Ctx<'_>) -> Option<TabLink> {
    let block = ctx.env.rex_block.clone().filter(|b| !b.is_empty())?;
    let rex = RexCli::new(session.config.timeouts().rex);
    let own = block.clone();
    let place = std::sync::OnceLock::<rexomp_domain::ports::BlockPlace>::new();
    let locate = move || -> Option<Place> {
        let found = match place.get() {
            Some(found) => found.clone(),
            None => rex.block_inspect(&own).ok()?,
        };
        let rect = rex
            .session_view(&found.session_id)
            .ok()?
            .tree_of(&own)?
            .rect(&own)?;
        let window = found.block.window_id.clone();
        let _ = place.set(found);
        Some(Place { window, rect })
    };
    Some(TabLink {
        root: session.dir.path().join("screensaver"),
        block,
        locate: Box::new(locate),
    })
}

#[cfg(test)]
mod tests {
    use rexomp_tui::def::{DEFAULT, Definitions, LayerText};
    use rexomp_tui::templates::get_template;
    use toml_edit::{DocumentMut, Item};

    use std::collections::HashMap;

    use super::{DashHost, Tails, get_missing_panels, stage_templates};
    use crate::cli::trigger::{Broken, Listed, Listing};
    use serde_json::json;

    #[test]
    fn the_review_message_covers_only_open_threads() {
        let thread = |path: &str, comments: &[(&str, &str)]| {
            let nodes: Vec<_> = comments
                .iter()
                .map(|(login, body)| json!({"author": {"login": login}, "body": body, "pullRequestReview": {"state": "COMMENTED"}}))
                .collect();
            json!({"isResolved": false, "isOutdated": false, "path": path, "line": 1, "comments": {"nodes": nodes}})
        };
        let answered = thread("a.rs", &[("bob", "fix a"), ("me", "done")]);
        assert_eq!(
            DashHost::build_review(&json!({"viewer": "me", "threads": [answered.clone()]})),
            (0, 0, None)
        );
        let open = thread("b.rs", &[("bob", "fix b")]);
        assert_eq!(
            DashHost::build_review(&json!({"viewer": "me", "threads": [answered, open]})),
            (
                1,
                1,
                Some(
                    "Fix these unresolved review comments on the pull request: b.rs:1: fix b"
                        .to_owned()
                )
            )
        );
    }

    #[test]
    fn a_thread_is_classified_by_resolution_review_state_badge_and_last_author() {
        let thread = |resolved: bool, outdated: bool, state: &str, comments: &[(&str, &str)]| {
            let nodes: Vec<_> = comments
                .iter()
                .map(|(login, body)| json!({"author": {"login": login}, "body": body, "pullRequestReview": {"state": state}}))
                .collect();
            json!({"isResolved": resolved, "isOutdated": outdated, "comments": {"nodes": nodes}})
        };
        let classify = |t: &serde_json::Value| DashHost::classify_thread(t, "me");
        let badge = "[![issue(blocking)](https://img.shields.io/badge/x)](https://pullpo.io/cc?l=issue&d=blocking) Fix it";
        assert_eq!(
            classify(&thread(true, true, "CHANGES_REQUESTED", &[("bob", "x")])),
            ("resolved", "resolved")
        );
        assert_eq!(
            classify(&thread(false, true, "CHANGES_REQUESTED", &[("bob", "x")])),
            ("outdated", "outdated")
        );
        assert_eq!(
            classify(&thread(
                false,
                false,
                "CHANGES_REQUESTED",
                &[("bob", "x"), ("me", "ok")]
            )),
            ("answered", "blocking")
        );
        assert_eq!(
            classify(&thread(
                false,
                false,
                "COMMENTED",
                &[("bob", badge), ("me", "ok")]
            )),
            ("answered", "blocking")
        );
        assert_eq!(
            classify(&thread(
                false,
                false,
                "COMMENTED",
                &[("bob", "x"), ("me", "ok")]
            )),
            ("answered", "answered")
        );
        assert_eq!(
            classify(&thread(
                false,
                false,
                "COMMENTED",
                &[("me", "x"), ("bob", "no")]
            )),
            ("open", "open")
        );
        assert_eq!(
            DashHost::classify_review(&json!({"state": "CHANGES_REQUESTED", "body": "Redo"})),
            Some("blocking")
        );
        assert_eq!(
            DashHost::classify_review(&json!({"state": "CHANGES_REQUESTED", "body": " "})),
            None
        );
        assert_eq!(
            DashHost::classify_review(&json!({"state": "APPROVED", "body": "Nice"})),
            None
        );
    }

    fn collect(tails: &Tails<Vec<String>>, path: &std::path::Path) -> Vec<String> {
        tails
            .scan(path, |seen, line| seen.push(line.to_owned()))
            .unwrap()
    }

    #[test]
    fn a_tail_reads_only_whole_new_lines_and_starts_over_when_the_file_shrinks() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.jsonl");
        let tails = Tails::new(u64::MAX);
        std::fs::write(&path, "a\nb\npart").unwrap();
        assert_eq!(collect(&tails, &path), ["a", "b"]);

        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        std::io::Write::write_all(&mut file, b"ial\nc\n").unwrap();
        assert_eq!(collect(&tails, &path), ["a", "b", "partial", "c"]);
        assert_eq!(collect(&tails, &path), ["a", "b", "partial", "c"]);

        std::fs::write(&path, "x\n").unwrap();
        assert_eq!(collect(&tails, &path), ["x"]);
    }

    #[test]
    fn a_first_read_of_a_long_file_starts_at_the_first_whole_line_of_its_window() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.jsonl");
        std::fs::write(&path, "aaaa\nbb\ncc\n").unwrap();
        assert_eq!(collect(&Tails::new(5), &path), ["cc"]);
    }

    #[test]
    fn porcelain_v2_entries_read_as_v1_codes() {
        let entry = DashHost::status_entry;
        assert_eq!(
            entry("1 M. N... 100644 100644 100644 abc abc src/a b.rs"),
            Some(('M', ' ', "src/a b.rs".to_owned()))
        );
        assert_eq!(
            entry("2 R. N... 100644 100644 100644 abc abc R100 new.rs\told.rs"),
            Some(('R', ' ', "old.rs -> new.rs".to_owned()))
        );
        assert_eq!(
            entry("u UU N... 100644 100644 100644 100644 a b c both.rs"),
            Some(('U', 'U', "both.rs".to_owned()))
        );
        assert_eq!(entry("? new dir/"), Some(('?', '?', "new dir/".to_owned())));
        assert_eq!(entry("# branch.head main"), None);
    }

    #[test]
    fn the_triggers_source_lists_each_trigger_then_each_file_that_does_not_load() {
        let source = DashHost::triggers(Listing {
            triggers: vec![Listed {
                id: "pr-reviews".to_owned(),
                source: "builtin:github.pr_review",
                action: "spawn",
                every: "2m".to_owned(),
                file: "triggers/pr-reviews.toml".to_owned(),
                last_run_ms: Some(42),
                next_run_ms: Some(120_042),
                last_error: Some("gh: timed out".to_owned()),
                seen: Some(3),
                fired: 2,
                events: vec![
                    rexomp_store::triggers::FiredEvent {
                        at_ms: 90,
                        title: "Fix login redirect".to_owned(),
                        target: "review-pr-22360".to_owned(),
                    },
                    rexomp_store::triggers::FiredEvent {
                        at_ms: 60,
                        title: "Typo in README".to_owned(),
                        target: "master".to_owned(),
                    },
                ],
            }],
            errors: vec![Broken {
                id: "slack".to_owned(),
                file: "triggers/slack.toml".to_owned(),
                error: "unknown source".to_owned(),
            }],
        });
        let rows = source
            .items
            .iter()
            .map(|item| serde_json::Value::Object(item.clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            rows,
            [
                serde_json::json!({
                    "id": "pr-reviews", "source": "builtin:github.pr_review", "action": "spawn", "every": "2m",
                    "file": "triggers/pr-reviews.toml", "last_run": 42, "next_run": 120_042, "error": "gh: timed out", "seen": 3, "fired": 2,
                }),
                serde_json::json!({ "event_at": 90, "event_title": "Fix login redirect", "event_target": "review-pr-22360" }),
                serde_json::json!({ "event_at": 60, "event_title": "Typo in README", "event_target": "master" }),
                serde_json::json!({ "id": "slack", "file": "triggers/slack.toml", "error": "unknown source" }),
            ]
        );
    }

    fn get_ids(value: &toml_edit::Value) -> Vec<String> {
        match value {
            toml_edit::Value::Array(array) => array
                .iter()
                .flat_map(|item| {
                    item.as_str()
                        .map_or_else(|| get_ids(item), |id| vec![id.to_owned()])
                })
                .collect(),
            toml_edit::Value::InlineTable(table) => {
                table.iter().flat_map(|(_, item)| get_ids(item)).collect()
            }
            _ => Vec::new(),
        }
    }

    fn get_layout_ids(text: &str) -> Vec<Vec<String>> {
        let doc = text.parse::<DocumentMut>().unwrap();
        doc["views"]["master"]["layouts"]
            .as_array_of_tables()
            .into_iter()
            .flat_map(|tables| tables.iter())
            .map(|table| {
                table
                    .get("root")
                    .and_then(Item::as_value)
                    .map(get_ids)
                    .unwrap_or_default()
            })
            .collect()
    }

    #[test]
    fn a_staged_file_without_layouts_gets_the_default_ones_with_the_template_after_active() {
        let worktrees = get_template("worktrees").unwrap();
        let staged =
            stage_templates("[views.master]\nframe = \"rounded\"\n", &[worktrees]).unwrap();
        let expected = get_layout_ids(DEFAULT)
            .into_iter()
            .map(|ids| {
                ids.into_iter()
                    .flat_map(|id| {
                        let after = (id == "active").then(|| "worktrees".to_owned());
                        std::iter::once(id).chain(after)
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert!(
            expected
                .iter()
                .all(|ids| ids.contains(&"worktrees".to_owned()))
        );
        assert_eq!(get_layout_ids(&staged), expected);
        assert_eq!(
            get_ids(
                staged.parse::<DocumentMut>().unwrap()["views"]["master"]["panes"]
                    .as_value()
                    .unwrap()
            ),
            [
                "status",
                "version",
                "whats_new",
                "deploy",
                "usage",
                "active",
                "worktrees",
                "done"
            ]
        );
        let def = Definitions::load(&[
            LayerText {
                file: None,
                text: DEFAULT.to_owned(),
            },
            LayerText {
                file: None,
                text: staged,
            },
        ])
        .unwrap();
        assert!(def.panels.contains_key("worktrees"));
        assert_eq!(
            def.views["master"].layouts.len(),
            get_layout_ids(DEFAULT).len()
        );
    }

    #[test]
    fn actions_and_triggers_join_the_first_overview_pane() {
        let picked = [
            get_template("actions").unwrap(),
            get_template("triggers").unwrap(),
        ];
        let staged = stage_templates("", &picked).unwrap();
        assert_eq!(
            staged.parse::<DocumentMut>().unwrap()["views"]["master"]["panes"]
                .as_value()
                .unwrap()
                .to_string()
                .trim(),
            r#"[["status", "version", "whats_new", "deploy", "usage", "actions", "triggers"], "active", "done"]"#
        );
    }

    #[test]
    fn existing_layouts_only_get_the_template_ids() {
        let worktrees = get_template("worktrees").unwrap();
        let staged = stage_templates(
            "[[views.master.layouts]]\nwhen = \"width >= 100\"\nroot = { row = [{ col = [\"done\", \"active\"] }, { col = [\"usage\"] }] }\n\n[[views.master.layouts]]\nwhen = \"true\"\nroot = { row = [{ col = [\"done\"] }, { col = [\"usage\", \"worktrees\"] }] }\n",
            &[worktrees],
        )
        .unwrap();
        assert_eq!(
            get_layout_ids(&staged),
            [
                vec!["done", "active", "worktrees", "usage"],
                vec!["done", "usage", "worktrees"],
            ]
        );
        let staged = stage_templates(
            "[[views.master.layouts]]\nwhen = \"true\"\nroot = { row = [{ col = [\"done\"] }, { col = [\"usage\"] }] }\n",
            &[worktrees],
        )
        .unwrap();
        assert_eq!(
            get_layout_ids(&staged),
            [vec!["done", "worktrees", "usage"]]
        );
    }

    #[test]
    fn an_installed_panel_keeps_its_staged_table_and_gets_the_missing_ones() {
        let issues = get_template("issues").unwrap();
        let staged =
            stage_templates("[panels.issues]\ntitle = \"Mine\"\n", &[issues, issues]).unwrap();
        let doc = staged.parse::<DocumentMut>().unwrap();
        assert_eq!(doc["panels"]["issues"]["title"].as_str(), Some("Mine"));
        assert!(doc["panels"]["issues"].get("widget").is_none());
        assert_eq!(
            doc["panels"]["issues_stories"]["source"].as_str(),
            Some("plugin:issues/notion.stories")
        );
    }

    #[test]
    fn installing_a_template_records_its_revision() {
        let issues = get_template("issues").unwrap();
        let staged = stage_templates("[templates]\nworktrees = 1\n", &[issues]).unwrap();
        let doc = staged.parse::<DocumentMut>().unwrap();
        assert_eq!(
            doc["templates"]["issues"].as_integer(),
            Some(i64::from(issues.revision))
        );
        assert_eq!(doc["templates"]["worktrees"].as_integer(), Some(1));
    }

    #[test]
    fn a_customized_master_view_misses_the_unrecorded_panels_newer_than_the_first_release() {
        let user = "[views.master]\npanes = [\"status\", \"active\", \"done\"]\n\n[[views.master.layouts]]\nwhen = \"true\"\nroot = { col = [\"status\", \"active\", \"done\"] }\n";
        let def = Definitions::load(&[
            LayerText {
                file: None,
                text: DEFAULT.to_owned(),
            },
            LayerText {
                file: None,
                text: user.to_owned(),
            },
        ])
        .unwrap();
        let docs = [user.parse::<DocumentMut>().unwrap()];
        let ids = |recorded: &[(&str, u32)]| {
            let recorded = recorded
                .iter()
                .map(|(id, revision)| ((*id).to_owned(), *revision))
                .collect::<HashMap<_, _>>();
            get_missing_panels(&docs, &def.views["master"], &recorded)
                .iter()
                .map(|panel| panel.id)
                .collect::<Vec<_>>()
        };
        assert!(ids(&[]).contains(&"version"));
        assert!(!ids(&[("version", 1)]).contains(&"version"));
        assert!(!ids(&[]).contains(&"deploy"));
        assert!(!ids(&[]).contains(&"children"));
    }

    #[test]
    fn whats_new_groups_settings_and_templates_since_the_seen_version_and_nothing_on_a_first_run() {
        assert!(DashHost::setup_new(None, &[]).items.is_empty());
        let data = DashHost::setup_new(Some("0.9.0"), &[]);
        let count = |group: &str| {
            data.items
                .iter()
                .filter(|item| item["group"] == group)
                .count()
        };
        assert_eq!(data.meta["settings"], count("Settings"));
        assert_eq!(data.meta["templates"], count("Templates"));
        assert_eq!(count("Settings") + count("Templates"), data.items.len());
        assert_eq!(data.meta["seen"], "0.9.0");
        assert!(
            data.items
                .iter()
                .any(|item| item["group"] == "Templates" && item["name"] == "worktrees")
        );
        assert!(data.items.iter().any(|item| {
            item["group"] == "Settings"
                && item["name"] == "user.name"
                && item["description"]
                    .as_str()
                    .is_some_and(|text| text.starts_with("Your name"))
        }));
        let other = rexomp_config::keys()
            .into_iter()
            .filter(|key| key.choice == rexomp_config::Choice::Other)
            .map(|key| key.path)
            .collect::<Vec<_>>();
        assert!(!other.is_empty());
        assert!(data.items.iter().all(|item| {
            item["group"] != "Settings" || !other.iter().any(|path| item["name"] == path.as_str())
        }));
        assert!(
            DashHost::setup_new(Some(env!("CARGO_PKG_VERSION")), &[])
                .items
                .is_empty()
        );
    }

    fn tab(slug: &str, parent: Option<&str>) -> rexomp_domain::state::RexompTab {
        serde_json::from_value(serde_json::json!({
            "slug": slug, "type": "Fix", "title": slug, "branch": slug, "base": "origin/main",
            "worktree": format!("/w/{slug}"), "location_policy": "sibling", "status": "active",
            "created_at": 1, "parent": parent,
        }))
        .unwrap()
    }

    #[test]
    fn children_follow_their_parent_in_its_group_and_an_orphan_keeps_its_place() {
        let (a, b) = (tab("a", None), tab("b", None));
        let (b1, b2, orphan) = (
            tab("b1", Some("b")),
            tab("b2", Some("b")),
            tab("x1", Some("x")),
        );
        fn row<'a>(
            w: &'a rexomp_domain::state::RexompTab,
            group: &str,
        ) -> (&'a rexomp_domain::state::RexompTab, serde_json::Value) {
            (w, serde_json::json!({"slug": w.slug, "group": group}))
        }
        let nested = DashHost::nest(vec![
            row(&b2, "Waiting"),
            row(&a, "Working"),
            row(&orphan, "Open"),
            row(&b, "Finished"),
            row(&b1, "Working"),
        ]);
        let seen: Vec<(&str, &str)> = nested
            .iter()
            .map(|(w, row)| (w.slug.as_str(), row["group"].as_str().unwrap()))
            .collect();
        assert_eq!(
            seen,
            [
                ("a", "Working"),
                ("x1", "Open"),
                ("b", "Finished"),
                ("b2", "Finished"),
                ("b1", "Finished"),
            ]
        );
        assert_eq!(DashHost::listed_name(&b1), "↳ [Fix] b1");
        assert_eq!(DashHost::listed_name(&b), "[Fix] b");
    }

    #[test]
    fn a_child_s_last_report_is_its_newest_one_in_any_inbox_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let post = |dir: &str, id: &str, kind: &str, from: &str, text: &str| {
            let dir = root.join(dir);
            std::fs::create_dir_all(&dir).unwrap();
            let message = serde_json::json!({"id": id, "kind": kind, "from": from, "text": text});
            std::fs::write(dir.join(format!("{id}.json")), message.to_string()).unwrap();
        };
        post("done", "01A", "report", "c1", "PR #8 opened");
        post("done", "01B", "report", "c2", "blocked on\n  the API");
        post("held/block-1", "01C", "report", "c1", "PR #8 merged");
        post("new", "01D", "wrap", "c1", "wrapped");
        post("new", "01E", "report", "other", "not a child");
        let reports = DashHost::last_reports(root, &["c1", "c2", "c3"]);
        assert_eq!(reports.len(), 2);
        assert_eq!(reports["c1"], "PR #8 merged");
        assert_eq!(reports["c2"], "blocked on the API");
    }
}
