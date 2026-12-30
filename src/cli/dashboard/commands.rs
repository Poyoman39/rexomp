use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use rexomp_client::layout::LayoutExec;
use rexomp_client::lifecycle::message::MessageCommand;
use rexomp_client::lifecycle::{Console, Failure};
use rexomp_client::pane::PaneSpec;
use rexomp_config::SubagentView;
use rexomp_config::history::Versioned;
use rexomp_core::session::Session;
use rexomp_domain::inbox::MessageKind;
use rexomp_domain::ports::Rex;
use rexomp_domain::state::PaneKind;
use rexomp_rex::RexCli;
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_tui::button;
use rexomp_tui::def::Definitions;
use rexomp_tui::screensaver::tab::{Place, TabLink};
use rexomp_tui::shell::{self, Host, ShellConfig};
use rexomp_tui::templates;

use super::Files;
use super::apply::{
    Staged, apply_staged, default_slug, get_template, get_upgrade_request, to_failure,
    with_fragments,
};
use super::host::DashHost;
use super::prompt::sample;
use super::subagents;
use crate::cli::attachments::Attachments;
use crate::cli::master::{Launch, MasterCli};
use crate::cli::shared::Shared;

pub(super) fn run_band(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    files: &Files,
    view: String,
    slug: Option<String>,
    panels: Vec<String>,
    staging: bool,
) -> Result<ExitCode, Failure> {
    let host = Arc::new(DashHost::new(session, ctx, &view, slug.clone()));
    let is_panel = view == subagents::VIEW;
    if !is_panel {
        host.refresh_fragments();
    }
    let cache = session.dir.path().join("cache").join("sources");
    // One panel per agent: each has its own rows, gone with it.
    let cache = match host.anchor.as_deref().filter(|_| is_panel) {
        Some(anchor) => cache.join(format!("{view}-{}", anchor.replace([':', '/'], "_"))),
        None => cache.join(slug.as_deref().unwrap_or(&view)),
    };
    let ui = &session.config;
    // The screensaver would cover a subagent asking the user.
    let idle = if ui.screensaver_enabled() && !is_panel {
        ui.screensaver_idle_minutes()
    } else {
        0
    };
    let ended = shell::run(
        ShellConfig {
            view,
            panels,
            project: session.project.clone(),
            files: with_fragments(session, files.live()),
            staged: staging.then(|| shell::Staged {
                dir: files.staging_dir(),
                files: with_fragments(session, files.staged()),
            }),
            // The whole config dir: definitions, source scripts and config.toml
            // (`ui.button_style` applies live); and the plugins' panel fragments.
            watch: vec![
                session.config_home.join("rexomp"),
                session.dir.path().join("cache").join("plugins"),
            ],
            cache: cache.clone(),
            idle_minutes: idle,
            tab: (!is_panel).then(|| build_tab_link(session, ctx)).flatten(),
        },
        host,
    );
    if is_panel {
        let _ = fs::remove_dir_all(&cache);
    }
    ended.map_err(|e| Failure::new(1, e.to_string()))?;
    Ok(ExitCode::SUCCESS)
}

/// Opens the panel of subagents beside `anchor` unless it is there, when `ui.subagent_view`
/// asks for one.
pub(crate) fn ensure_panel(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    anchor: &str,
) -> Result<(), Failure> {
    if session.config.subagent_view() == SubagentView::Panes {
        return Ok(());
    }
    let args = ["--view", subagents::VIEW].map(str::to_owned);
    let spec = PaneSpec {
        anchor: anchor.to_owned(),
        kind: PaneKind::Panel,
        label: "Subagents".to_owned(),
        key: None,
        rows: None,
        argv: Launch::dashboard_argv(ctx, anchor, &args),
        cwd: ctx.root.clone(),
    };
    LayoutExec::open(ctx, &spec).map(drop)
}

pub(super) fn render(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    paths: Vec<PathBuf>,
    view: String,
    slug: Option<String>,
    width: u16,
    height: u16,
) -> Result<ExitCode, Failure> {
    let host = DashHost::new(session, ctx, &view, slug);
    host.write_fragments();
    let def = Definitions::layers(&with_fragments(session, paths))
        .and_then(|layers| Definitions::load(&layers))
        .map_err(|errors| to_failure(&errors))?;
    let text = shell::render_text(def, &view, &session.project, &host, width, height);
    print!("{text}");
    Ok(ExitCode::SUCCESS)
}

pub(super) fn check(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    files: &Files,
    live: bool,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    let staged = !live && files.staging_dir().is_dir();
    let paths = if staged { files.staged() } else { files.live() };
    let which = if staged { "staged" } else { "live" };
    let def = match Definitions::layers(&paths).and_then(|layers| Definitions::load(&layers)) {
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
    let host = DashHost::new(session, ctx, "master", None);
    let slug = default_slug(session);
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
            let ids =
                shell::text_sources(def.clone(), "rexomp_tab", &session.project, tab_host, &TAB);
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
                sample(data)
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

pub(super) fn apply(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    files: &Files,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    match apply_staged(session, ctx, files)? {
        Staged::Applied(message) => {
            console.out(&message);
            if std::env::var_os("REXOMP_CLOSE_ON_APPLY").is_some()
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
    }
}

pub(super) fn undo(files: &Files, console: &mut dyn Console) -> Result<ExitCode, Failure> {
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

pub(super) fn history(files: &Files, console: &mut dyn Console) -> Result<ExitCode, Failure> {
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

pub(super) fn diff(files: &Files, console: &mut dyn Console) -> Result<ExitCode, Failure> {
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

pub(super) fn gap(
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    files: &Files,
    text: Vec<String>,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    let file = files.dir.join("gaps.md");
    fs::create_dir_all(&files.dir).map_err(|e| Failure::new(1, e.to_string()))?;
    let mut gaps = fs::read_to_string(&file).unwrap_or_else(|_| "# Dashboard gaps\n\nRequests the dashboard could not express; turn them into rexomp feature requests.\n\n".to_owned());
    gaps.push_str(&format!("- {} {}\n", ctx.today(), text.join(" ")));
    fs::write(&file, gaps).map_err(|e| Failure::new(1, e.to_string()))?;
    console.out(&format!("recorded in {}", file.display()));
    Ok(ExitCode::SUCCESS)
}

pub(super) fn edit(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    files: &Files,
    model: Option<String>,
    stdin: bool,
    text: Vec<String>,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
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
    let text = Attachments::hand_over(ctx.dir, text)?;
    // From a rexompTab's Rex tab, "the pane" is that rexompTab's Work pane.
    let text = match std::env::var("REXOMP_SLUG") {
        Ok(slug) if std::env::var("REXOMP_ROLE").ok().as_deref() == Some("rexomp_tab") => {
            format!(
                "{text}\n\n(Asked from the Rex tab of rexompTab {slug}: unless the request names the dashboard, it is about the Work pane, `[views.rexomp_tab]`; `rexomp dashboard render --staging --view rexomp_tab --slug {slug} --width 80 --height 30` shows it.)"
            )
        }
        _ => text,
    };
    MasterCli::dashboard(session, ctx, model.as_deref(), &text, console, &[])
}

pub(super) fn demo(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    plain: bool,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    use std::io::IsTerminal;
    let (look, warning) = DashHost::new(session, ctx, "master", None).look();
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

pub(super) fn list_templates(console: &mut dyn Console) -> Result<ExitCode, Failure> {
    templates::TEMPLATES.iter().for_each(|template| {
        console.out(&format!(
            "{}  (revision {})  {}",
            template.name, template.revision, template.description
        ))
    });
    Ok(ExitCode::SUCCESS)
}

pub(super) fn preview(name: String, width: u16, height: u16) -> Result<ExitCode, Failure> {
    use std::io::IsTerminal;
    let buf = get_template(&name)?
        .render_preview(width, height, shell::now_ms())
        .map_err(|errors| to_failure(&errors))?;
    let text = if std::io::stdout().is_terminal() {
        rexomp_tui::text::ansi(&buf)
    } else {
        rexomp_tui::text::plain(&buf)
    };
    print!("{text}");
    Ok(ExitCode::SUCCESS)
}

pub(super) fn upgrade_failed(
    session: &Session,
    name: String,
    reason: String,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    MessageCommand::post(
        &session.dir,
        SystemClock.millis(),
        &InboxTarget::Masters,
        MessageKind::Item,
        "dashboard".to_owned(),
        &format!("Dashboard upgrade of {name} failed: {reason}"),
    )?;
    console.out("sent to the master");
    Ok(ExitCode::SUCCESS)
}

pub(super) fn deliver_inbox(
    session: &Session,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    let masters =
        Inbox::request_delivery(&session.dir).map_err(|e| Failure::new(1, e.to_string()))?;
    console.out(&if masters == 0 {
        "no held messages".to_owned()
    } else {
        format!("handed the held messages over to {masters} master(s)")
    });
    Ok(ExitCode::SUCCESS)
}

pub(super) fn open_panes(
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
    let (def, _) = shell::load(&with_fragments(session, files.live()), &host.plugins());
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
pub(super) fn show(
    session: &Session,
    ctx: &rexomp_client::lifecycle::Ctx<'_>,
    view: &str,
    slug: Option<String>,
    console: &mut dyn Console,
) -> Result<ExitCode, Failure> {
    let block = Shared::get_anchor_block(ctx)?;
    let mut args = vec!["--view".to_owned(), view.to_owned(), "--staging".to_owned()];
    let label = if view == "rexomp_tab" {
        let slug = slug
            .or_else(|| default_slug(session))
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
