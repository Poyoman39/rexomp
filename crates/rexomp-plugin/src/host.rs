//! The enabled plugins of one project, and every call the core makes to them (§16.3, §16.4).
//! A disabled plugin is not instantiated: no process, no source, no hook.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rexomp_domain::clock::Clock;
use serde::Serialize;
use serde_json::{Value, json};

use crate::api::{
    ActionSpec, Consent, Context, DataList, InitCommand, Persona, Plugin, PluginError, Route,
    Services, SetupStep, Status, Verdict, method, parse,
};
use crate::builtin;
use crate::catalog::Catalog;
use crate::external::{External, Spawner};
use crate::manifest::{Contribution, Hook, Manifest, MemoryAccess};

pub struct Setup {
    pub enabled: Vec<String>,
    pub catalog: Catalog,
    /// Each plugin's `[plugins.<name>]` table.
    pub configs: BTreeMap<String, Value>,
    pub context: Context,
    pub services: Arc<dyn Services>,
    pub clock: Arc<dyn Clock>,
    pub spawner: Arc<dyn Spawner>,
    /// `logs/plugins/` of the project's state dir.
    pub logs: PathBuf,
    /// Clients reach external plugins through the core, and run them here only while it is
    /// unreachable; the core itself has none.
    pub route: Option<Arc<dyn Route>>,
}

pub struct Plugins {
    /// By name, so hooks run in a stable order.
    plugins: Vec<Arc<dyn Plugin>>,
    /// Enabled names that could not load, with why.
    problems: Vec<(String, String)>,
    catalog: Catalog,
}

/// What a lifecycle point's hooks said.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HookReport {
    /// The first refusal: `(plugin, reason, guide)`.
    pub veto: Option<(String, String, Option<String>)>,
    pub notes: Vec<String>,
    /// Skipped hooks, or failed best-effort ones.
    pub warnings: Vec<String>,
    /// Post-hooks that failed: a wrap counts its step as failed (exit 3).
    pub failed: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SlashCommand {
    pub plugin: String,
    /// `rx-<plugin>-<name>`.
    pub name: String,
    pub description: String,
    pub template: String,
}

/// A persona-only plugin: `personas/*.md` next to its manifest, no process.
struct StaticPersonas {
    manifest: Manifest,
}

impl Plugin for StaticPersonas {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn call(&self, method: &str, _: Value, _: Duration) -> Result<Value, PluginError> {
        match method {
            method::PERSONA_LIST => Ok(json!(
                self.manifest.dir.as_deref().map_or_else(Vec::new, |dir| {
                    builtin::personas::Personas::read_dir(&dir.join("personas"))
                })
            )),
            other => Err(PluginError::unsupported(&self.manifest.name, other)),
        }
    }
}

/// A process started during a core outage gets this long to stop once the core is back.
const RELEASE_GRACE: Duration = Duration::from_secs(1);

/// An external plugin hosted by the core when it can, else here (P1).
struct Routed {
    route: Arc<dyn Route>,
    local: External,
}

impl Routed {
    /// The core answered: a local process started during an outage is no longer needed.
    fn release(&self) {
        if self.local.status().running {
            self.local.shutdown(RELEASE_GRACE);
        }
    }
}

impl Plugin for Routed {
    fn manifest(&self) -> &Manifest {
        self.local.manifest()
    }

    fn call(&self, method: &str, params: Value, deadline: Duration) -> Result<Value, PluginError> {
        let name = &self.local.manifest().name;
        match self.route.call(name, method, &params, deadline) {
            Some(answer) => {
                self.release();
                answer
            }
            None => self.local.call(method, params, deadline),
        }
    }

    fn command(
        &self,
        name: &str,
        args: &[String],
        tty: bool,
        deadline: Duration,
        out: &mut dyn FnMut(&str),
    ) -> Result<i32, PluginError> {
        let plugin = &self.local.manifest().name;
        match self.route.command(plugin, name, args, tty, deadline) {
            Some(answer) => {
                self.release();
                let (code, lines) = answer?;
                lines.iter().for_each(|line| out(line));
                Ok(code)
            }
            None => self.local.command(name, args, tty, deadline, out),
        }
    }

    fn status(&self) -> Status {
        self.local.status()
    }

    fn shutdown(&self, grace: Duration) {
        self.local.shutdown(grace);
    }
}

impl Plugins {
    /// Plugins already made: embedding and tests.
    pub fn of(plugins: Vec<Arc<dyn Plugin>>) -> Plugins {
        let mut plugins = plugins;
        plugins.sort_by(|a, b| a.manifest().name.cmp(&b.manifest().name));
        Plugins {
            plugins,
            problems: Vec::new(),
            catalog: Catalog::default(),
        }
    }

    pub fn new(setup: Setup) -> Plugins {
        let mut names = setup.enabled.clone();
        names.sort();
        names.dedup();
        let mut plugins: Vec<Arc<dyn Plugin>> = Vec::new();
        let mut problems = Vec::new();
        for name in names {
            let Some(entry) = setup.catalog.get(&name) else {
                problems.push((name.clone(), "not installed".to_owned()));
                continue;
            };
            let manifest = match &entry.manifest {
                Ok(manifest) => manifest.clone(),
                Err(error) => {
                    problems.push((name.clone(), error.clone()));
                    continue;
                }
            };
            let config = setup.configs.get(&name).cloned().unwrap_or(Value::Null);
            let plugin: Option<Arc<dyn Plugin>> = if entry.builtin {
                builtin::create(
                    manifest,
                    &setup.context,
                    &config,
                    Arc::clone(&setup.services),
                )
            } else if manifest.command.is_empty() {
                Some(Arc::new(StaticPersonas { manifest }))
            } else {
                let init = setup.context.initialize_params(&manifest, &config);
                let local = External::new(
                    manifest,
                    init,
                    setup.logs.join(format!("{name}.log")),
                    Arc::clone(&setup.spawner),
                    Arc::clone(&setup.services),
                    Arc::clone(&setup.clock),
                );
                Some(match &setup.route {
                    Some(route) => Arc::new(Routed {
                        route: Arc::clone(route),
                        local,
                    }),
                    None => Arc::new(local),
                })
            };
            match plugin {
                Some(plugin) => plugins.push(plugin),
                None => problems.push((name, "cannot be created".to_owned())),
            }
        }
        Plugins {
            plugins,
            problems,
            catalog: setup.catalog,
        }
    }

    pub fn names(&self) -> Vec<&str> {
        self.plugins
            .iter()
            .map(|p| p.manifest().name.as_str())
            .collect()
    }

    pub fn problems(&self) -> &[(String, String)] {
        &self.problems
    }

    pub fn get(&self, name: &str) -> Result<&Arc<dyn Plugin>, PluginError> {
        self.plugins
            .iter()
            .find(|p| p.manifest().name == name)
            .ok_or_else(|| match self.catalog.get(name) {
                Some(_) => PluginError::Disabled(name.to_owned()),
                None => PluginError::Unknown(name.to_owned()),
            })
    }

    fn with(&self, what: Contribution) -> impl Iterator<Item = &Arc<dyn Plugin>> {
        self.plugins
            .iter()
            .filter(move |p| p.manifest().contributes(what))
    }

    fn contributing(
        &self,
        name: &str,
        what: Contribution,
    ) -> Result<&Arc<dyn Plugin>, PluginError> {
        let plugin = self.get(name)?;
        if plugin.manifest().contributes(what) {
            Ok(plugin)
        } else {
            Err(PluginError::unsupported(
                name,
                &format!("{what:?}").to_lowercase(),
            ))
        }
    }

    /// Plugins that contribute a hook or a source start with the core (§16.6).
    pub fn start_eager(&self) -> Vec<(String, PluginError)> {
        self.plugins
            .iter()
            .filter(|p| p.manifest().eager())
            .filter_map(|p| p.start().err().map(|e| (p.manifest().name.clone(), e)))
            .collect()
    }

    pub fn data_list(&self, name: &str) -> Result<DataList, PluginError> {
        let plugin = self.contributing(name, Contribution::Data)?;
        let value = plugin.call(
            method::DATA_LIST,
            Value::Null,
            plugin.manifest().timeouts.call(),
        )?;
        parse(name, "data/list", value)
    }

    /// The panel fragments of every enabled source plugin, merged below the user's files.
    pub fn panels(&self) -> Vec<(String, String)> {
        self.with(Contribution::Data)
            .filter_map(|p| {
                let name = p.manifest().name.clone();
                let panels = self.data_list(&name).ok()?.default_panels?;
                Some((name, panels))
            })
            .collect()
    }

    pub fn fetch(&self, name: &str, source: &str, params: Value) -> Result<Value, PluginError> {
        let plugin = self.contributing(name, Contribution::Data)?;
        plugin.call(
            method::DATA_FETCH,
            json!({ "source": source, "params": params }),
            plugin.manifest().timeouts.render(),
        )
    }

    pub fn actions(&self, name: &str) -> Result<Vec<ActionSpec>, PluginError> {
        let plugin = self.contributing(name, Contribution::Action)?;
        let value = plugin.call(
            method::ACTION_LIST,
            Value::Null,
            plugin.manifest().timeouts.call(),
        )?;
        parse(name, "action/list", value)
    }

    /// `none` consent is refused when the manifest or the action asks for confirmation.
    pub fn invoke(
        &self,
        name: &str,
        action: &str,
        target: Value,
        consent: Consent,
    ) -> Result<Value, PluginError> {
        let plugin = self.contributing(name, Contribution::Action)?;
        if consent == Consent::None {
            let confirm = plugin.manifest().permissions.confirm_actions
                || self
                    .actions(name)?
                    .iter()
                    .any(|a| a.id == action && (a.confirm || a.destructive));
            if confirm {
                return Err(PluginError::Refused(format!(
                    "{name}/{action} needs your consent: run it from a terminal or pass --yes"
                )));
            }
        }
        plugin.call(
            method::ACTION_INVOKE,
            json!({ "id": action, "target": target, "consent": consent }),
            plugin.manifest().timeouts.call(),
        )
    }

    /// `rexomp <plugin> <command>`: only the commands its manifest declares.
    pub fn command(
        &self,
        name: &str,
        command: &str,
        args: &[String],
        tty: bool,
        out: &mut dyn FnMut(&str),
    ) -> Result<i32, PluginError> {
        let plugin = self.get(name)?;
        let manifest = plugin.manifest();
        if !manifest.commands.iter().any(|c| c.name == command) {
            let known: Vec<&str> = manifest.commands.iter().map(|c| c.name.as_str()).collect();
            return Err(PluginError::failed(
                name,
                format!("no command {command} (commands: {})", known.join(", ")),
            ));
        }
        plugin.command(command, args, tty, manifest.timeouts.render(), out)
    }

    /// Runs every hook of `hook`, in name order, each within §16.4's deadline.
    pub fn hooks(&self, hook: Hook, payload: &Value) -> HookReport {
        let mut report = HookReport::default();
        for plugin in self
            .plugins
            .iter()
            .filter(|p| p.manifest().hooks.contains(&hook))
        {
            let manifest = plugin.manifest();
            let name = &manifest.name;
            let required = manifest.required_hooks.contains(&hook);
            match plugin.call(hook.method(), payload.clone(), hook.deadline()) {
                Ok(value) if hook.is_pre() => match Verdict::from_json(&value) {
                    Verdict::Veto { reason, guide } => {
                        report.veto = Some((name.clone(), reason, guide));
                        return report;
                    }
                    Verdict::Continue { notes, .. } => {
                        report
                            .notes
                            .extend(notes.into_iter().map(|n| format!("{name}: {n}")));
                    }
                },
                Ok(_) => {}
                Err(error) if hook.is_pre() && required => {
                    report.veto = Some((
                        name.clone(),
                        format!("required {} hook failed: {error}", hook.name()),
                        None,
                    ));
                    return report;
                }
                Err(error) if hook.is_pre() => report
                    .warnings
                    .push(format!("{} hook skipped: {error}", hook.name())),
                Err(error) => {
                    let line = format!("{} hook failed: {error}", hook.name());
                    report.warnings.push(line.clone());
                    report.failed.push(line);
                }
            }
        }
        report
    }

    /// The init of a new worktree: every init source's commands, in name order.
    pub fn init_commands(&self, rexomp_tab: &Value) -> (Vec<InitCommand>, Vec<String>) {
        self.init_calls(method::INIT_COMMANDS, rexomp_tab, |value| {
            serde_json::from_value::<Vec<InitCommand>>(value).ok()
        })
    }

    /// What undoes a killed init: every source's cleanup command.
    pub fn cleanup_commands(&self, rexomp_tab: &Value) -> (Vec<InitCommand>, Vec<String>) {
        self.init_calls(method::INIT_CLEANUP, rexomp_tab, |value| {
            serde_json::from_value::<Option<InitCommand>>(value)
                .ok()
                .map(|c| c.into_iter().collect())
        })
    }

    fn init_calls(
        &self,
        call: &str,
        rexomp_tab: &Value,
        read: impl Fn(Value) -> Option<Vec<InitCommand>>,
    ) -> (Vec<InitCommand>, Vec<String>) {
        let mut commands = Vec::new();
        let mut warnings = Vec::new();
        for plugin in self.with(Contribution::Init) {
            let name = &plugin.manifest().name;
            match plugin
                .call(
                    call,
                    json!({ "rexomp_tab": rexomp_tab }),
                    plugin.manifest().timeouts.call(),
                )
                .map(&read)
            {
                Ok(Some(found)) => commands.extend(found.into_iter().map(|mut c| {
                    c.plugin = name.clone();
                    c
                })),
                Ok(None) => warnings.push(format!("{name}: bad {call} answer")),
                Err(error) => warnings.push(error.to_string()),
            }
        }
        (commands, warnings)
    }

    pub fn personas(&self) -> Vec<Persona> {
        let mut all: Vec<Persona> = Vec::new();
        for plugin in self.with(Contribution::Persona) {
            let found = plugin
                .call(
                    method::PERSONA_LIST,
                    Value::Null,
                    plugin.manifest().timeouts.call(),
                )
                .ok()
                .and_then(|v| serde_json::from_value::<Vec<Persona>>(v).ok())
                .unwrap_or_default();
            for persona in found {
                if !all.iter().any(|p| p.name == persona.name) {
                    all.push(persona);
                }
            }
        }
        all
    }

    /// The persona's text with its rules, for the role prompts.
    pub fn persona(&self, name: &str) -> Option<String> {
        self.personas()
            .into_iter()
            .find(|p| p.name == name)
            .map(|p| format!("{}\n{}", builtin::personas::RULES, p.text))
    }

    /// Every setup step plugins offer, with its state (§19).
    pub fn setup_steps(&self) -> Vec<(String, SetupStep)> {
        let mut steps = Vec::new();
        for plugin in self.with(Contribution::Setup) {
            let name = &plugin.manifest().name;
            let found = plugin
                .call(
                    method::SETUP_DETECT,
                    Value::Null,
                    plugin.manifest().timeouts.call(),
                )
                .and_then(|v| parse::<Vec<SetupStep>>(name, "setup/detect", v));
            match found {
                Ok(found) => steps.extend(found.into_iter().map(|s| (name.clone(), s))),
                Err(error) => steps.push((
                    name.clone(),
                    SetupStep {
                        id: "error".to_owned(),
                        title: format!("{name} setup"),
                        state: "optional".to_owned(),
                        detail: Some(error.to_string()),
                    },
                )),
            }
        }
        steps
    }

    pub fn setup_run(&self, name: &str, step: &str) -> Result<Value, PluginError> {
        let plugin = self.contributing(name, Contribution::Setup)?;
        plugin.call(
            method::SETUP_RUN,
            json!({ "id": step }),
            plugin.manifest().timeouts.render(),
        )
    }

    /// `memory/changed` to the plugins allowed to read memory.
    pub fn memory_changed(&self, path: &str, rev: &str) {
        for plugin in self.with(Contribution::Memory) {
            if plugin.manifest().permissions.memory != MemoryAccess::None {
                plugin.notify(method::MEMORY_CHANGED, json!({ "path": path, "rev": rev }));
            }
        }
    }

    /// The omp slash commands of enabled plugins: manifest data, no process.
    pub fn slash_commands(&self) -> Vec<SlashCommand> {
        self.plugins
            .iter()
            .flat_map(|p| {
                let manifest = p.manifest();
                manifest.omp_commands.iter().map(|c| SlashCommand {
                    plugin: manifest.name.clone(),
                    name: crate::manifest::OmpCommand::slash_name(&manifest.name, &c.name),
                    description: c.description.clone(),
                    template: c.template.clone(),
                })
            })
            .collect()
    }

    pub fn status(&self) -> Vec<(String, Status)> {
        self.plugins
            .iter()
            .map(|p| (p.manifest().name.clone(), p.status()))
            .collect()
    }

    /// Every plugin at once, each given `grace` to answer `shutdown` before it is ended, so
    /// this returns within about `grace` whatever the plugins do.
    pub fn shutdown(&self, grace: Duration) {
        std::thread::scope(|scope| {
            for plugin in &self.plugins {
                scope.spawn(move || plugin.shutdown(grace));
            }
        });
    }
}

#[cfg(test)]
mod tests;
