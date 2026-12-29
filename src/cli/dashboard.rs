//! `rexomp dashboard …` (§17, §18): the master's dashboard panes, the Work pane band, and the
//! `/rx-dashboard` agent edits them with. Built-in sources and action effects live here; the
//! renderer in `rexomp-tui` knows only definitions.

mod actions;
mod apply;
mod cache;
mod commands;
mod git;
mod host;
mod pr;
mod prompt;
mod sources;
mod subagents;
mod tabs;
mod tiles;
mod transcript;
mod watch;

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Subcommand;
use rexomp_client::lifecycle::{Console, Failure};
use rexomp_core::session::Session;
use rexomp_tui::def;

use apply::get_template;
pub(super) use apply::{apply_templates, get_installed, get_upgrade_request};
pub(super) use commands::ensure_panel;
pub(super) use prompt::agent_context;
use prompt::{schema, sources};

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
    match command {
        DashboardCommand::Run {
            view,
            slug,
            panels,
            staging,
        } => commands::run_band(session, ctx, &files, view, slug, panels, staging),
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
            commands::render(session, ctx, paths, view, slug, width, height)
        }
        DashboardCommand::Panes => commands::open_panes(session, ctx, &files),
        DashboardCommand::Show { view, slug } => commands::show(session, ctx, &view, slug, console),
        DashboardCommand::Check { live } => commands::check(session, ctx, &files, live, console),
        DashboardCommand::Apply => commands::apply(session, ctx, &files, console),
        DashboardCommand::Undo => commands::undo(&files, console),
        DashboardCommand::History => commands::history(&files, console),
        DashboardCommand::Diff => commands::diff(&files, console),
        DashboardCommand::Gap { text } => commands::gap(ctx, &files, text, console),
        DashboardCommand::Schema => {
            console.out(&schema(session));
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Sources => {
            console.out(&sources(session, &files));
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Edit { model, stdin, text } => {
            commands::edit(session, ctx, &files, model, stdin, text, console)
        }
        DashboardCommand::Demo { plain } => commands::demo(session, ctx, plain, console),
        DashboardCommand::Templates { name: None } => commands::list_templates(console),
        DashboardCommand::Templates { name: Some(name) } => {
            print!("{}", get_template(&name)?.toml);
            Ok(ExitCode::SUCCESS)
        }
        DashboardCommand::Preview {
            name,
            width,
            height,
        } => commands::preview(name, width, height),
        DashboardCommand::UpgradeFailed { name, reason } => {
            commands::upgrade_failed(session, name, reason, console)
        }
        DashboardCommand::DeliverInbox => commands::deliver_inbox(session, console),
    }
}

#[cfg(test)]
mod tests;
