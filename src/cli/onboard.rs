use std::fs::{self, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use rexomp_client::editor::Editor;
use rexomp_client::lifecycle::agent_pane::AgentPane;
use rexomp_client::lifecycle::{Console, Ctx, Failure};
use rexomp_client::setup::Detected;
use rexomp_config::edit::{ConfigEdit, Scope};
use rexomp_config::{Choice, SetupProgress, Sources, Value};
use rexomp_omp::prompt::Role;
use rexomp_plugin::builtin;
use rexomp_plugin::manifest::SettingKind;
use rexomp_tui::button::Look;
use rexomp_tui::onboarding::{
    self, OnboardingHost, OnboardingInput, Outcome, Setting, SettingChoice,
};
use rexomp_tui::templates::{self, TEMPLATES};
use rexomp_tui::theme::Theme;

use super::master::MasterCli;
use rexomp_core::session::Session;

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub(super) struct OnboardCli;

impl OnboardCli {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn run(
        session: &Session,
        ctx: &Ctx<'_>,
        new: bool,
        dismiss: bool,
        pane: bool,
        zoom: bool,
        step: Option<String>,
        console: &mut dyn Console,
    ) -> Result<ExitCode, Failure> {
        match (dismiss, pane) {
            (true, _) => Self::dismiss(session, console),
            (false, true) => Self::open_pane(ctx, new, zoom, step, console),
            (false, false) => Self::show(session, ctx, new, step).map(|_| ExitCode::SUCCESS),
        }
    }

    pub(super) fn show(
        session: &Session,
        ctx: &Ctx<'_>,
        new: bool,
        step: Option<String>,
    ) -> Result<Outcome, Failure> {
        let sources = MasterCli::get_sources(ctx)?;
        let progress = SetupProgress::load(&session.config_home);
        let found = MasterCli::get_detected(session, ctx, &sources)
            .map(get_found)
            .unwrap_or_default();
        let settings = get_entries()
            .into_iter()
            .filter(|(path, ..)| path != "ui.panel_colors")
            .map(|(path, choice, since, simple, description)| Setting {
                choice,
                simple,
                current: get_current(session, &path),
                detected: found
                    .iter()
                    .find(|(found_path, _)| *found_path == path)
                    .and_then(|(_, value)| value.clone()),
                since,
                description,
                path,
            })
            .collect();
        let input = OnboardingInput {
            settings,
            templates: TEMPLATES.iter().collect(),
            done: if new { Vec::new() } else { progress.done },
            installed: super::dashboard::get_installed(session),
            seen: progress.seen,
            current: VERSION.to_owned(),
            look: get_look(session),
            step,
        };
        thread::scope(|scope| {
            let mut host = Host {
                session,
                ctx,
                sources,
                record: !new,
                scope,
            };
            onboarding::run(input, &mut host)
        })
        .map_err(|e| Failure::new(1, format!("onboarding: {e}")))
    }

    fn dismiss(session: &Session, console: &mut dyn Console) -> Result<ExitCode, Failure> {
        save_seen(session).map_err(|e| Failure::new(1, e.to_string()))?;
        console.out(&format!(
            "rexomp: what's new up to {VERSION} dismissed; `rexomp onboard` goes through everything"
        ));
        Ok(ExitCode::SUCCESS)
    }

    fn open_pane(
        ctx: &Ctx<'_>,
        new: bool,
        zoom: bool,
        step: Option<String>,
        console: &mut dyn Console,
    ) -> Result<ExitCode, Failure> {
        let block = get_anchor_block(ctx)?;
        let label = if new {
            "Onboarding: what's new"
        } else {
            "Onboarding"
        };
        let argv = [
            format!("REXOMP_ANCHOR_BLOCK={block}"),
            ctx.env.bin.display().to_string(),
            "onboard".to_owned(),
        ]
        .into_iter()
        .chain(new.then(|| "--new".to_owned()))
        .chain(
            step.into_iter()
                .flat_map(|step| ["--step".to_owned(), step]),
        );
        let pane = AgentPane::open_pane(
            ctx,
            &block,
            "onboarding",
            "onboarding",
            "onboarding",
            label,
            argv,
        )?;
        if zoom {
            ctx.rex
                .block_zoom(&pane)
                .map_err(|e| Failure::new(1, e.to_string()))?;
        }
        console.out(&format!("{label} opened beside the master"));
        Ok(ExitCode::SUCCESS)
    }
}

fn get_anchor_block(ctx: &Ctx<'_>) -> Result<String, Failure> {
    std::env::var("REXOMP_ANCHOR_BLOCK")
        .ok()
        .filter(|block| !block.is_empty())
        .or_else(|| ctx.env.rex_block.clone())
        .ok_or_else(|| Failure::new(1, "run this inside a Rex pane (no REX_BLOCK)"))
}

pub(super) fn get_key_pairs() -> Vec<(String, String, String)> {
    get_entries()
        .into_iter()
        .map(|(path, _, since, _, description)| (path, since, description))
        .collect()
}

fn get_entries() -> Vec<(String, SettingChoice, String, bool, String)> {
    let config_keys = rexomp_config::keys().into_iter().filter_map(|key| {
        Some((
            key.path,
            to_setting_choice(key.choice)?,
            key.since.to_owned(),
            key.simple,
            key.description.to_owned(),
        ))
    });
    let plugin_keys = builtin::NAMES
        .into_iter()
        .filter_map(builtin::manifest)
        .flat_map(|manifest| {
            let name = manifest.name;
            manifest.settings.into_iter().map(move |setting| {
                (
                    format!("plugins.{name}.{}", setting.key),
                    match setting.kind {
                        SettingKind::Bool => SettingChoice::Bool,
                        SettingKind::Str => SettingChoice::Text,
                    },
                    setting.since,
                    matches!(setting.kind, SettingKind::Bool),
                    setting.description,
                )
            })
        });
    config_keys.chain(plugin_keys).collect()
}

fn get_found(detected: Detected) -> [(&'static str, Option<String>); 4] {
    [
        ("user.name", Some(detected.rexomp.user_name)),
        ("user.language", Some(detected.rexomp.language)),
        (
            "editor.command",
            detected.editor.resolved.map(|editor| editor.argv.join(" ")),
        ),
        (
            "worktree.tasks.zed_tasks",
            detected.zed_tasks.map(|file| file.display().to_string()),
        ),
    ]
}

fn to_setting_choice(choice: Choice) -> Option<SettingChoice> {
    match choice {
        Choice::Text => Some(SettingChoice::Text),
        Choice::Bool => Some(SettingChoice::Bool),
        Choice::Enum(values) => Some(SettingChoice::Enum(
            values.iter().map(|value| (*value).to_owned()).collect(),
        )),
        Choice::Other => None,
    }
}

fn get_look(session: &Session) -> Look {
    let style = get_current(session, "ui.button_style");
    let icons = get_current(session, "ui.icons").and_then(|raw| raw.parse().ok());
    Theme::apply_config(
        get_current(session, "ui.color_theme").as_deref(),
        get_current(session, "ui.panel_colors").as_deref(),
    );
    Look::from_config(
        style.as_deref(),
        icons,
        get_current(session, "ui.button_compact").as_deref(),
        get_current(session, "ui.button_images").and_then(|raw| raw.parse().ok()),
    )
    .0
}

fn get_current(session: &Session, path: &str) -> Option<String> {
    rexomp_config::get(session.config.tree(), &path.split('.').collect::<Vec<_>>())
        .and_then(|node| to_text(&node.value))
}

fn to_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) | Value::Datetime(text) => Some(text.clone()),
        Value::Boolean(flag) => Some(flag.to_string()),
        Value::Integer(number) => Some(number.to_string()),
        Value::Float(number) => Some(number.to_string()),
        Value::Array(_) | Value::Table(_) => None,
    }
}

pub(super) fn save_seen(session: &Session) -> std::io::Result<()> {
    SetupProgress {
        seen: Some(VERSION.to_owned()),
        done: Vec::new(),
        upgraded: Vec::new(),
    }
    .save(&session.config_home)
}

fn write_read_only(file: &Path, text: &str) -> io::Result<()> {
    fs::remove_file(file).or_else(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            Ok(())
        } else {
            Err(e)
        }
    })?;
    fs::write(file, text)?;
    fs::set_permissions(file, Permissions::from_mode(0o444))
}

struct Host<'s, 'c, 't> {
    session: &'s Session,
    ctx: &'s Ctx<'c>,
    sources: Sources,
    record: bool,
    scope: &'t thread::Scope<'t, 's>,
}

impl Host<'_, '_, '_> {
    fn open_in_editor(&self, file: &Path) -> Result<String, String> {
        Editor::from_config(&self.session.config)?.open(
            file,
            &self.session.root,
            &self.session.dir.logs().join("editor.log"),
        )
    }
}

impl OnboardingHost for Host<'_, '_, '_> {
    fn set(&mut self, path: &str, raw: &str) -> Result<String, String> {
        let edit = ConfigEdit::new(&self.sources, Scope::Global)
            .ok_or_else(|| "no global config file".to_owned())?;
        edit.set(path, raw)
            .map(|_| format!("set {path} = {raw} in {}", edit.file().display()))
            .map_err(|e| e.to_string())
    }

    fn apply_templates(&mut self, names: &[&str]) -> Receiver<Result<String, String>> {
        let picked = names
            .iter()
            .filter_map(|name| templates::get_template(name))
            .collect::<Vec<_>>();
        let session = self.session;
        let (sender, receiver) = mpsc::channel();
        self.scope.spawn(move || {
            let result = session
                .ctx()
                .and_then(|ctx| {
                    super::dashboard::apply_templates(session, &ctx, &picked, &mut Silent)
                })
                .map_err(|e| e.message);
            let _ = sender.send(result);
        });
        receiver
    }

    fn open_config(&mut self) -> Result<String, String> {
        let edit = ConfigEdit::new(&self.sources, Scope::Global)
            .ok_or_else(|| "no global config file".to_owned())?;
        let file = edit.file();
        file.parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| OpenOptions::new().create(true).append(true).open(file))
            .map_err(|e| format!("{}: {e}", file.display()))?;
        self.open_in_editor(file)
    }

    fn open_defaults(&mut self) -> Result<String, String> {
        let file = self.session.dir.path().join("defaults.toml");
        write_read_only(&file, &rexomp_config::render_defaults())
            .map_err(|e| format!("{}: {e}", file.display()))?;
        self.open_in_editor(&file)
    }

    fn open_setup(&mut self) -> Result<String, String> {
        let block = get_anchor_block(self.ctx).map_err(|e| e.message)?;
        AgentPane::open(self.ctx, &block, Role::Setup.name(), "Config", "", &[])
            .map(|()| "the setup agent opened beside the master".to_owned())
            .map_err(|e| e.message)
    }

    fn mark_done(&mut self, step: &str) {
        if self.record {
            let progress = SetupProgress::load(&self.session.config_home);
            let _ = SetupProgress {
                done: progress
                    .done
                    .into_iter()
                    .filter(|done| done != step)
                    .chain(std::iter::once(step.to_owned()))
                    .collect(),
                seen: progress.seen,
                upgraded: progress.upgraded,
            }
            .save(&self.session.config_home);
        }
    }

    fn finish(&mut self) {
        let _ = save_seen(self.session);
    }
}

struct Silent;

impl Console for Silent {
    fn out(&mut self, _: &str) {}
    fn warn(&mut self, _: &str) {}
}
