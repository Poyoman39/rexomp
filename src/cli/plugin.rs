//! `rexomp plugin list|info|enable|disable|logs|setup` and `rexomp <plugin> <command>`
//! (§16.3, §16.5). Enabling edits `plugins.enabled` in the user's config, with history.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::Subcommand;
use rexomp_client::plugins::{ClientPlugins, Where};
use rexomp_config::edit::{ConfigEdit, Scope};
use rexomp_config::{Loader, Sources};
use rexomp_core::plugins::MakePlugins;
use rexomp_plugin::api::{PluginError, Services};
use rexomp_plugin::catalog::Catalog;
use rexomp_plugin::host::Plugins;
use rexomp_plugin::manifest::Manifest;
use rexomp_proto::rpc::{Message, method};
use rexomp_store::clock::SystemClock;
use rexomp_store::paths::StateDir;
use serde_json::{Value, json};

use rexomp_core::session::Session;
use super::shared::Shared;

const CONFIG_DEADLINE: Duration = Duration::from_millis(500);
const CORE_DEADLINE: Duration = Duration::from_millis(500);

/// Your plugins: list, inspect, enable, disable, read their logs.
#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Built-in and installed plugins (`~/.config/rexomp/plugins/<name>/plugin.toml`): enabled,
    /// running, and why one cannot load.
    List {
        #[arg(long)]
        json: bool,
    },
    /// A plugin's manifest, state and log file.
    Info { name: String },
    /// Add a plugin to `plugins.enabled` in your config (with history); the core picks it up.
    Enable { name: String },
    /// Remove a plugin from `plugins.enabled`: it stops, and its panels, commands and hooks go.
    Disable { name: String },
    /// The last lines of a plugin's log (its stderr and its `log` messages).
    Logs {
        name: String,
        #[arg(long, default_value_t = 40)]
        lines: usize,
    },
    /// Run a plugin's setup step (`setup detect` lists them).
    Setup { name: String, step: String },
    /// The omp slash commands of enabled plugins, as JSON (the omp extension reads them).
    #[command(name = "omp-commands", hide = true)]
    OmpCommands,
}

pub struct PluginCli;

impl PluginCli {
    /// For `core run`: the project's plugins, built again with a fresh config on reload.
    pub fn maker(dir: &StateDir) -> Option<Box<MakePlugins>> {
        let session = Shared::session().ok()?;
        let (dir, root, project) = (dir.clone(), session.root.clone(), session.project.clone());
        Some(Box::new(move |services: Arc<dyn Services>| {
            let Some(sources) = Self::sources(&root, &project) else {
                return Plugins::of(Vec::new());
            };
            let config = Loader::default().load(&sources, CONFIG_DEADLINE).config;
            let config_dir = sources.config_home.join("rexomp");
            Plugins::new(ClientPlugins::setup(
                &Where {
                    dir: &dir,
                    root: &root,
                    project: &project,
                    config_dir: &config_dir,
                    config: &config,
                },
                services,
                Arc::new(SystemClock),
                false,
            ))
        }))
    }

    fn sources(root: &Path, project: &str) -> Option<Sources> {
        Sources::from_process(Some(rexomp_config::Project {
            root: root.to_owned(),
            name: project.to_owned(),
        }))
    }

    /// The core's view of its plugins, or `None` when it is down.
    pub(super) fn core(dir: &StateDir, call: &str) -> Option<Value> {
        use std::io::{BufRead, BufReader, Write};
        let stream = std::os::unix::net::UnixStream::connect(dir.socket()).ok()?;
        stream.set_read_timeout(Some(CORE_DEADLINE)).ok()?;
        let mut writer = stream.try_clone().ok()?;
        writer
            .write_all(Message::request(1, call, ()).line().as_bytes())
            .ok()?;
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).ok()?;
        serde_json::from_str::<Message>(&line).ok()?.result
    }

    /// `rexomp <plugin> <command> [args…]`.
    pub fn external(args: Vec<String>) -> ExitCode {
        let [plugin, rest @ ..] = args.as_slice() else {
            return Shared::fail("no command");
        };
        let session = match Shared::session() {
            Ok(session) => session,
            Err(error) => return Shared::fail(error.message),
        };
        let Some((command, args)) = rest.split_first() else {
            return match session.plugins.get(plugin) {
                Ok(found) => {
                    let manifest = found.manifest();
                    println!("{plugin}: {}", manifest.description);
                    for command in &manifest.commands {
                        println!(
                            "  rexomp {plugin} {}  {}",
                            command.name, command.description
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(error) => Shared::fail(Self::explain(&error)),
            };
        };
        let tty = std::io::stdout().is_terminal();
        match session
            .plugins
            .command(plugin, command, args, tty, &mut |line| println!("{line}"))
        {
            Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
            Err(error) => Shared::fail(Self::explain(&error)),
        }
    }

    fn explain(error: &PluginError) -> String {
        match error {
            PluginError::Unknown(name) => format!(
                "no command or plugin `{name}`: `rexomp --help` lists commands, `rexomp plugin list` plugins"
            ),
            PluginError::Disabled(name) => {
                format!("{name} is not enabled: rexomp plugin enable {name}")
            }
            other => other.to_string(),
        }
    }
}

pub fn run(args: Args) -> ExitCode {
    let session = match Shared::session() {
        Ok(session) => session,
        Err(error) => return Shared::fail(error.message),
    };
    let config_dir = session.config_home.join("rexomp");
    let catalog = ClientPlugins::catalog(&config_dir);
    let enabled = session.config.plugins_enabled();
    let result = match args.command {
        Command::List { json } => list(&session, &catalog, &enabled, json),
        Command::Info { name } => info(&session, &catalog, &enabled, &name),
        Command::Enable { name } => toggle(&session, &catalog, &enabled, &name, true),
        Command::Disable { name } => toggle(&session, &catalog, &enabled, &name, false),
        Command::Logs { name, lines } => logs(&session.dir, &name, lines),
        Command::Setup { name, step } => session
            .plugins
            .setup_run(&name, &step)
            .map(|value| {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&value).unwrap_or_default()
                )
            })
            .map_err(|e| PluginCli::explain(&e)),
        Command::OmpCommands => omp_commands(&session),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => Shared::fail(error),
    }
}

fn log_file(dir: &StateDir, name: &str) -> PathBuf {
    ClientPlugins::logs(dir).join(format!("{name}.log"))
}

fn list(
    session: &Session,
    catalog: &Catalog,
    enabled: &[String],
    json: bool,
) -> Result<(), String> {
    let core = PluginCli::core(&session.dir, method::PLUGIN_STATUS);
    let rows: Vec<Value> = catalog
        .entries
        .iter()
        .map(|entry| {
            let status = core.as_ref().and_then(|c| c.get(&entry.name)).cloned();
            json!({
                "name": entry.name,
                "builtin": entry.builtin,
                "enabled": enabled.contains(&entry.name),
                "description": entry.manifest.as_ref().map(|m| m.description.clone()).unwrap_or_default(),
                "problem": entry.manifest.as_ref().err(),
                "core": status,
            })
        })
        .collect();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&rows).map_err(|e| e.to_string())?
        );
        return Ok(());
    }
    for row in &rows {
        let state = match (row["enabled"].as_bool(), &row["core"]) {
            (Some(false), _) => "disabled".to_owned(),
            (_, Value::Object(core)) if core.get("broken") == Some(&json!(true)) => {
                "enabled, crashed (disabled until the core restarts)".to_owned()
            }
            (_, Value::Object(core)) if core.get("running") == Some(&json!(true)) => format!(
                "enabled, running in the core (pid {})",
                core.get("pid").and_then(Value::as_u64).unwrap_or(0)
            ),
            _ if row["builtin"] == json!(true) => "enabled, built-in".to_owned(),
            _ => "enabled".to_owned(),
        };
        let what = match row["problem"].as_str() {
            Some(problem) => format!("cannot load: {problem}"),
            None => row["description"].as_str().unwrap_or_default().to_owned(),
        };
        println!(
            "{:<16} {state:<40} {what}",
            row["name"].as_str().unwrap_or_default()
        );
    }
    for name in enabled.iter().filter(|n| catalog.get(n).is_none()) {
        println!("{name:<16} {:<40} not installed", "enabled");
    }
    Ok(())
}

fn info(
    session: &Session,
    catalog: &Catalog,
    enabled: &[String],
    name: &str,
) -> Result<(), String> {
    let entry = catalog
        .get(name)
        .ok_or_else(|| format!("no plugin {name}: rexomp plugin list"))?;
    let manifest: &Manifest = entry
        .manifest
        .as_ref()
        .map_err(|problem| format!("{name}: {problem}"))?;
    let core =
        PluginCli::core(&session.dir, method::PLUGIN_STATUS).and_then(|c| c.get(name).cloned());
    let mut out = serde_json::to_value(manifest).map_err(|e| e.to_string())?;
    out["builtin"] = json!(entry.builtin);
    out["enabled"] = json!(enabled.iter().any(|e| e == name));
    out["dir"] = json!(manifest.dir);
    out["core"] = core.unwrap_or(Value::Null);
    out["log"] = json!(log_file(&session.dir, name));
    println!(
        "{}",
        serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn toggle(
    session: &Session,
    catalog: &Catalog,
    enabled: &[String],
    name: &str,
    on: bool,
) -> Result<(), String> {
    if on {
        let entry = catalog.get(name).ok_or_else(|| {
            format!("no plugin {name}: install it in ~/.config/rexomp/plugins/{name}/ first")
        })?;
        entry
            .manifest
            .as_ref()
            .map_err(|problem| format!("{name} cannot load: {problem}"))?;
    }
    let mut list: Vec<String> = enabled.iter().filter(|n| *n != name).cloned().collect();
    if on {
        list.push(name.to_owned());
        list.sort();
    }
    if list == enabled {
        println!(
            "{name} is already {}",
            if on { "enabled" } else { "disabled" }
        );
        return Ok(());
    }
    let sources = PluginCli::sources(&session.root, &session.project).ok_or("no home directory")?;
    let edit = ConfigEdit::new(&sources, Scope::Global).ok_or("no config file")?;
    edit.set("plugins.enabled", &list.join(", "))
        .map_err(|e| e.to_string())?;
    let reloaded = PluginCli::core(&session.dir, method::PLUGIN_RELOAD).is_some();
    println!(
        "{name} {} in {} (plugins.enabled = [{}]){}",
        if on { "enabled" } else { "disabled" },
        edit.file().display(),
        list.join(", "),
        if reloaded {
            "; the core reloaded its plugins"
        } else {
            ""
        }
    );
    Ok(())
}

fn logs(dir: &StateDir, name: &str, lines: usize) -> Result<(), String> {
    let file = log_file(dir, name);
    let text = std::fs::read_to_string(&file)
        .map_err(|_| format!("no log yet for {name} ({})", file.display()))?;
    let all: Vec<&str> = text.lines().collect();
    for line in &all[all.len().saturating_sub(lines)..] {
        println!("{line}");
    }
    Ok(())
}

/// The cache the omp extension registers from at load, so commands exist at once.
pub fn omp_commands_cache(dir: &StateDir) -> PathBuf {
    dir.path().join("plugins").join("omp-commands.json")
}

fn omp_commands(session: &Session) -> Result<(), String> {
    let text =
        serde_json::to_string(&session.plugins.slash_commands()).map_err(|e| e.to_string())?;
    let cache = omp_commands_cache(&session.dir);
    if let Some(parent) = cache.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // Unchanged: only the mtime moves, so the extension sees the cache as fresh again.
    if std::fs::read_to_string(&cache).is_ok_and(|old| old == text) {
        let _ = std::fs::File::options()
            .write(true)
            .open(&cache)
            .and_then(|file| file.set_modified(std::time::SystemTime::now()));
    } else {
        let _ = std::fs::write(&cache, &text);
    }
    println!("{text}");
    Ok(())
}

/// For `setup detect`: the enabled plugins and the steps they offer (§19).
pub(super) fn detect(session: &Session) -> Value {
    json!({
        "enabled": session.config.plugins_enabled(),
        "problems": session.plugins.problems(),
        "steps": session.plugins.setup_steps().into_iter().map(|(plugin, step)| {
            json!({ "plugin": plugin, "id": step.id, "title": step.title, "state": step.state, "detail": step.detail })
        }).collect::<Vec<_>>(),
    })
}
