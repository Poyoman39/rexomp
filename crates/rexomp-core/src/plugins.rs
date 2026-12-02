//! The core hosts the project's external plugins (§16.6): one process each for every dashboard
//! and CLI, with supervision there, a short cache, and `data/invalidate` fanned out to every
//! subscribed dashboard.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};
use std::thread;
use std::time::{Duration, Instant};

use rexomp_client::plugins::LocalServices;
use rexomp_plugin::api::{PluginError, PostKind, Services, method as plugin_method};
use rexomp_plugin::host::Plugins;
use rexomp_plugin::manifest::{Hook, TIMEOUT_CAP_MS};
use rexomp_proto::rpc::{
    INVALID_PARAMS, Message, PLUGIN_FAILED, PLUGIN_NOT_HOSTED, PluginCall, PluginCommand,
    PluginCommandResult, PluginInvalidate, method, notification, topic,
};
use rexomp_store::paths::StateDir;
use serde_json::{Value, json};

use crate::server::Hub;

/// All plugins together get this long to answer `shutdown`, so the core stops in time.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(1);
/// Dashboards refetching together after an invalidate cost one call.
const CACHE: Duration = Duration::from_secs(5);

/// A socket error: its code and message.
type Refusal = (i64, String);
/// A hosted plugin, with what holds it (and its cache).
type Found = (Arc<Hosted>, Arc<dyn rexomp_plugin::api::Plugin>);

/// Builds the project's plugins with the core's services; again on `plugin.reload`.
pub type MakePlugins = dyn Fn(Arc<dyn Services>) -> Plugins + Send + Sync;

struct Hosted {
    plugins: Plugins,
    /// `data/fetch` answers by plugin and params.
    cache: Mutex<HashMap<(String, String), (Instant, Value)>>,
}

pub struct Hosting {
    current: Mutex<Option<Arc<Hosted>>>,
    make: Option<Box<MakePlugins>>,
    services: Arc<CoreServices>,
}

impl Hosting {
    pub fn new(hub: Arc<Hub>, dir: StateDir, make: Option<Box<MakePlugins>>) -> Arc<Hosting> {
        Arc::new_cyclic(|hosting| Hosting {
            current: Mutex::new(None),
            make,
            services: Arc::new(CoreServices {
                hub,
                dir,
                hosting: hosting.clone(),
            }),
        })
    }

    /// (Re)builds the plugins from the config; the old processes stop in the background, and
    /// plugins with a hook or a source start now (§16.6).
    pub fn reload(&self) {
        let Some(make) = &self.make else { return };
        let fresh = Arc::new(Hosted {
            plugins: make(Arc::clone(&self.services) as Arc<dyn Services>),
            cache: Mutex::new(HashMap::new()),
        });
        for (name, problem) in fresh.plugins.problems() {
            tracing::warn!(plugin = %name, "not loaded: {problem}");
        }
        let old = self.lock().replace(Arc::clone(&fresh));
        thread::spawn(move || {
            if let Some(old) = old {
                old.plugins.shutdown(SHUTDOWN_GRACE);
            }
            for (name, error) in fresh.plugins.start_eager() {
                tracing::warn!(plugin = %name, "did not start: {error}");
            }
        });
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Arc<Hosted>>> {
        self.current
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn hosted(&self) -> Option<Arc<Hosted>> {
        self.lock().clone()
    }

    pub fn shutdown(&self) {
        if let Some(hosted) = self.lock().take() {
            hosted.plugins.shutdown(SHUTDOWN_GRACE);
        }
    }

    /// Whether a plugin listens to memory: the core then works out which files changed.
    pub fn wants_memory(&self) -> bool {
        self.hosted().is_some_and(|h| {
            h.plugins.names().iter().any(|name| {
                h.plugins.get(name).is_ok_and(|p| {
                    p.manifest()
                        .contributes(rexomp_plugin::manifest::Contribution::Memory)
                })
            })
        })
    }

    /// `hook/masterStart`, in the background: nothing waits on it.
    pub fn master_started(&self, master: &Value) {
        if let Some(hosted) = self.hosted() {
            let master = master.clone();
            thread::spawn(move || hosted.plugins.hooks(Hook::MasterStart, &master));
        }
    }

    pub fn memory_changed(&self, path: &str, rev: &str) {
        if let Some(hosted) = self.hosted() {
            hosted.plugins.memory_changed(path, rev);
        }
    }

    pub fn sources(&self, plugin: &str) -> Result<Vec<String>, String> {
        let hosted = self.hosted().ok_or("plugins are not loaded")?;
        hosted
            .plugins
            .data_list(plugin)
            .map(|list| list.sources.into_iter().map(|source| source.id).collect())
            .map_err(|error| error.to_string())
    }

    pub fn fetch(&self, plugin: &str, source: &str) -> Result<Value, String> {
        let hosted = self.hosted().ok_or("plugins are not loaded")?;
        hosted
            .plugins
            .fetch(plugin, source, Value::Null)
            .map_err(|error| error.to_string())
    }

    fn invalidate(&self, plugin: &str) {
        if let Some(hosted) = self.hosted() {
            hosted
                .cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .retain(|(name, _), _| name != plugin);
        }
    }

    /// The `plugin.*` socket methods; `None` for any other method.
    pub fn handle(&self, message: &Message) -> Option<Option<Message>> {
        let id = message.id?;
        let answer = match message.method.as_deref()? {
            method::PLUGIN_CALL => match message.params::<PluginCall>() {
                Some(call) => self.call(&call),
                None => Err((INVALID_PARAMS, "invalid params".to_owned())),
            },
            method::PLUGIN_COMMAND => match message.params::<PluginCommand>() {
                Some(command) => self.command(&command),
                None => Err((INVALID_PARAMS, "invalid params".to_owned())),
            },
            method::PLUGIN_STATUS => Ok(self.status()),
            method::PLUGIN_RELOAD => {
                self.reload();
                Ok(Value::Null)
            }
            _ => return None,
        };
        Some(Some(match answer {
            Ok(result) => Message::reply(id, result),
            Err((code, error)) => Message::failure(id, code, error),
        }))
    }

    fn plugin(&self, name: &str) -> Result<Found, Refusal> {
        let not_hosted = || (PLUGIN_NOT_HOSTED, format!("{name}: not hosted by the core"));
        let hosted = self.hosted().ok_or_else(not_hosted)?;
        let plugin = Arc::clone(hosted.plugins.get(name).map_err(|_| not_hosted())?);
        Ok((hosted, plugin))
    }

    fn failed(error: &PluginError) -> Refusal {
        (PLUGIN_FAILED, error.to_string())
    }

    fn call(&self, call: &PluginCall) -> Result<Value, Refusal> {
        let (hosted, plugin) = self.plugin(&call.plugin)?;
        let deadline = Duration::from_millis(call.deadline_ms.min(TIMEOUT_CAP_MS));
        let key = (call.plugin.clone(), call.params.to_string());
        let cache = || hosted.cache.lock().unwrap_or_else(|p| p.into_inner());
        if call.method == plugin_method::DATA_FETCH
            && let Some((at, value)) = cache().get(&key)
            && at.elapsed() < CACHE
        {
            return Ok(value.clone());
        }
        let value = plugin
            .call(&call.method, call.params.clone(), deadline)
            .map_err(|e| Self::failed(&e))?;
        if call.method == plugin_method::DATA_FETCH {
            cache().insert(key, (Instant::now(), value.clone()));
        }
        Ok(value)
    }

    fn command(&self, command: &PluginCommand) -> Result<Value, Refusal> {
        let (_, plugin) = self.plugin(&command.plugin)?;
        let deadline = Duration::from_millis(command.deadline_ms.min(TIMEOUT_CAP_MS));
        let mut output = Vec::new();
        let code = plugin
            .command(
                &command.name,
                &command.args,
                command.tty,
                deadline,
                &mut |line| output.push(line.to_owned()),
            )
            .map_err(|e| Self::failed(&e))?;
        Ok(json!(PluginCommandResult { code, output }))
    }

    fn status(&self) -> Value {
        let Some(hosted) = self.hosted() else {
            return json!({});
        };
        let problems: serde_json::Map<String, Value> = hosted
            .plugins
            .problems()
            .iter()
            .map(|(name, problem)| (name.clone(), json!({ "problem": problem })))
            .collect();
        let mut all: serde_json::Map<String, Value> = hosted
            .plugins
            .status()
            .into_iter()
            .map(|(name, status)| (name, json!(status)))
            .collect();
        all.extend(problems);
        Value::Object(all)
    }
}

/// What the core does for its plugins.
struct CoreServices {
    hub: Arc<Hub>,
    dir: StateDir,
    hosting: Weak<Hosting>,
}

impl Services for CoreServices {
    fn invalidate(&self, plugin: &str, source: &str) {
        if let Some(hosting) = self.hosting.upgrade() {
            hosting.invalidate(plugin);
        }
        self.hub.broadcast(
            topic::PLUGINS,
            notification::PLUGIN_INVALIDATE,
            json!(PluginInvalidate {
                plugin: plugin.to_owned(),
                source: source.to_owned(),
            }),
        );
    }

    fn post(
        &self,
        plugin: &str,
        kind: PostKind,
        text: &str,
        reference: Option<&str>,
    ) -> Result<(), String> {
        LocalServices::post(&self.dir, plugin, kind, text, reference)
    }

    fn memory_read(&self, path: &str) -> Result<String, String> {
        LocalServices::read_memory(&self.dir, path)
    }

    fn log(&self, plugin: &str, level: &str, message: &str) {
        match level {
            "error" => tracing::error!(plugin, "{message}"),
            "warn" => tracing::warn!(plugin, "{message}"),
            "debug" => tracing::debug!(plugin, "{message}"),
            _ => tracing::info!(plugin, "{message}"),
        }
    }

    fn event(&self, plugin: &str, method: &str, params: &Value) {
        tracing::debug!(plugin, method, %params, "plugin event");
    }

    fn deployed(&self, info: &Value) {
        if let Some(hosted) = self.hosting.upgrade().and_then(|h| h.hosted()) {
            hosted.plugins.hooks(Hook::Deploy, info);
        }
    }
}

#[cfg(test)]
mod tests;
