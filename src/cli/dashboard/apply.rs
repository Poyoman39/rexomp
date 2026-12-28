use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use rexomp_client::lifecycle::{Console, Failure};
use rexomp_client::plugins::ClientPlugins;
use rexomp_config::SetupProgress;
use rexomp_config::history::Versioned;
use rexomp_core::session::Session;
use rexomp_domain::state::RexompTabStatus;
use rexomp_memory::Kit;
use rexomp_store::overlay::Overlay;
use rexomp_tui::def::{self, Definitions};
use rexomp_tui::shell::CommandRunner;
use rexomp_tui::templates::{self, BuiltinPanel, PanelTemplate};
use toml_edit::DocumentMut;

use super::Files;
use super::host::DashHost;
use crate::cli::master::MasterCli;

pub(super) enum Staged {
    Applied(String),
    DryRunFailed(String),
}

pub(super) fn apply_staged(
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
    let def = Definitions::layers(&staged)
        .and_then(|layers| Definitions::load(&layers))
        .map_err(|errors| to_failure(&errors))?;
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
    let upgraded =
        templates::get_upgraded(&before, &fs::read_to_string(&global).unwrap_or_default());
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

pub(crate) fn apply_templates(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    picked: &[&PanelTemplate],
    console: &mut dyn Console,
) -> Result<String, Failure> {
    let files = Files::new(session);
    files.seed().map_err(|e| Failure::new(1, e.to_string()))?;
    let global = files.staging_dir().join("dashboard.toml");
    let text = templates::stage_templates(&fs::read_to_string(&global).unwrap_or_default(), picked)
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
                session,
                ctx,
                None,
                &format!(
                    "Finish setting up the staged templates {names}: fill in their user values, then run check and apply."
                ),
                console,
                &[("REXOMP_CLOSE_ON_APPLY", "1".to_owned())],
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

pub(crate) fn get_installed(session: &Session) -> Vec<String> {
    get_effective(session)
        .map(|def| get_installed_in(&def))
        .unwrap_or_default()
}

fn get_effective(session: &Session) -> Option<def::Definition> {
    Definitions::layers(&with_fragments(session, Files::new(session).live()))
        .and_then(|layers| Definitions::load(&layers))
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

const FIRST_VERSION: &str = "1.0.0-rc.1";

pub(super) fn get_missing_panels(
    user: &[DocumentMut],
    master: &def::View,
    recorded: &HashMap<String, u32>,
) -> Vec<&'static BuiltinPanel> {
    let custom_master = user.iter().any(|doc| {
        doc.get("views")
            .and_then(|views| views.get("master"))
            .is_some_and(|view| view.get("panes").is_some() || view.get("layouts").is_some())
    });
    let original = Definitions::layers(&[])
        .and_then(|layers| Definitions::load(&layers))
        .ok();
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

pub(crate) struct UpgradeRequest {
    pub(crate) templates: Vec<&'static str>,
    pub(crate) panels: Vec<&'static str>,
    pub(crate) text: String,
}

pub(crate) fn get_upgrade_request(session: &Session) -> Option<UpgradeRequest> {
    let files = Files::new(session);
    let global = fs::read_to_string(files.dir.join("dashboard.toml")).unwrap_or_default();
    let recorded = templates::get_recorded(&global, "templates");
    let builtins = templates::get_recorded(&global, "builtins");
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

/// The plugins' panel fragments go below the user's files (§18.2).
pub(super) fn with_fragments(session: &Session, files: Vec<PathBuf>) -> Vec<PathBuf> {
    ClientPlugins::catalog(&session.config_home.join("rexomp"))
        .entries
        .iter()
        .map(|entry| DashHost::fragment(&session.dir, &entry.name))
        .chain(files)
        .collect()
}

/// The rexompTab a Work pane view is about: the asking one, else the newest live one.
pub(super) fn default_slug(session: &Session) -> Option<String> {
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

pub(super) fn to_failure(errors: &[def::DefError]) -> Failure {
    Failure::new(
        1,
        errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

pub(super) fn get_template(name: &str) -> Result<&'static templates::PanelTemplate, Failure> {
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
