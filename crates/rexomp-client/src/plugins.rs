//! Plugins seen from a client (§16.6): built-ins run here, external plugins run in the core when
//! it is up, here only while it is not.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rexomp_domain::clock::Clock;
use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_plugin::api::{Context, PluginError, PostKind, Route, Services};
use rexomp_plugin::catalog::Catalog;
use rexomp_plugin::external::ProcessSpawner;
use rexomp_plugin::host::{Plugins, Setup};
use rexomp_proto::rpc::{
    Message, PLUGIN_NOT_HOSTED, PluginCall, PluginCommand, PluginCommandResult, method,
};
use rexomp_store::clock::Millis;
use rexomp_store::inbox::Inbox;
use rexomp_store::paths::StateDir;
use serde_json::Value;

use crate::memory::MemoryClient;

/// Connecting to the core gives up after this; past it, the plugin runs here.
const CONNECT: Duration = Duration::from_millis(50);
/// The core enforces the deadline itself; this covers the trip.
const SLACK: Duration = Duration::from_millis(500);

/// What a client knows about its project, to build its plugins.
pub struct Where<'a> {
    pub dir: &'a StateDir,
    pub root: &'a Path,
    pub project: &'a str,
    /// `$XDG_CONFIG_HOME/rexomp`.
    pub config_dir: &'a Path,
    pub config: &'a rexomp_config::Config,
}

pub struct ClientPlugins;

impl ClientPlugins {
    pub fn context(at: &Where<'_>) -> Context {
        Context {
            project: at.project.to_owned(),
            root: at.root.to_owned(),
            state: at.dir.path().to_owned(),
            config: at.config_dir.to_owned(),
            worktrees: None,
        }
    }

    pub fn catalog(config_dir: &Path) -> Catalog {
        Catalog::discover(&config_dir.join("plugins"))
    }

    pub fn logs(dir: &StateDir) -> PathBuf {
        dir.logs().join("plugins")
    }

    /// The enabled plugins of this project; external ones go through the core when `route`.
    pub fn setup(
        at: &Where<'_>,
        services: Arc<dyn Services>,
        clock: Arc<dyn Clock>,
        route: bool,
    ) -> Setup {
        let enabled = at.config.plugins_enabled();
        let configs: BTreeMap<String, Value> = enabled
            .iter()
            .map(|name| (name.clone(), at.config.plugin_config(name)))
            .collect();
        Setup {
            enabled,
            catalog: Self::catalog(at.config_dir),
            configs,
            context: Self::context(at),
            services,
            clock,
            spawner: Arc::new(ProcessSpawner),
            logs: Self::logs(at.dir),
            route: route.then(|| Arc::new(CoreRoute::new(at.dir)) as Arc<dyn Route>),
        }
    }

    /// A client's plugins: the core hosts external ones, this process only while it is down.
    /// `deploy` hooks run when the deploy source sees production move.
    pub fn open(at: &Where<'_>, clock: Arc<dyn Clock>) -> (Arc<Plugins>, Arc<LocalServices>) {
        let services = Arc::new(LocalServices::new(at.dir.clone()));
        let plugins = Arc::new(Plugins::new(Self::setup(
            at,
            Arc::clone(&services) as Arc<dyn Services>,
            clock,
            true,
        )));
        let weak = Arc::downgrade(&plugins);
        services.on_deployed(move |info| {
            if let Some(plugins) = weak.upgrade() {
                plugins.hooks(rexomp_plugin::manifest::Hook::Deploy, info);
            }
        });
        (plugins, services)
    }
}

/// `plugin.call` and `plugin.command` on the core's socket.
pub struct CoreRoute {
    socket: PathBuf,
}

impl CoreRoute {
    pub fn new(dir: &StateDir) -> CoreRoute {
        CoreRoute {
            socket: dir.socket(),
        }
    }

    /// The core's answer; `None` when no core is there or it does not host the plugin.
    fn ask(
        &self,
        plugin: &str,
        method: &str,
        params: Value,
        deadline: Duration,
    ) -> Option<Result<Value, PluginError>> {
        let stream = UnixStream::connect(&self.socket).ok()?;
        stream.set_write_timeout(Some(CONNECT)).ok()?;
        stream.set_read_timeout(Some(deadline + SLACK)).ok()?;
        let mut reader = BufReader::new(stream.try_clone().ok()?);
        let mut writer = stream;
        writer
            .write_all(Message::request(1, method, params).line().as_bytes())
            .ok()?;
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(n) if n > 0 => {}
            // It took the call and went silent past the deadline: running the plugin here too
            // would double its effect.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Some(Err(PluginError::Timeout {
                    plugin: plugin.to_owned(),
                    ms: deadline.as_millis() as u64,
                }));
            }
            _ => return None,
        }
        let message: Message = serde_json::from_str(&line).ok()?;
        match message.error {
            Some(error) if error.code == PLUGIN_NOT_HOSTED => None,
            Some(error) if error.code == rexomp_proto::rpc::METHOD_NOT_FOUND => None,
            Some(error) => Some(Err(PluginError::Refused(error.message))),
            None => Some(Ok(message.result.unwrap_or(Value::Null))),
        }
    }
}

impl Route for CoreRoute {
    fn call(
        &self,
        plugin: &str,
        call: &str,
        params: &Value,
        deadline: Duration,
    ) -> Option<Result<Value, PluginError>> {
        let request = PluginCall {
            plugin: plugin.to_owned(),
            method: call.to_owned(),
            params: params.clone(),
            deadline_ms: deadline.as_millis() as u64,
        };
        self.ask(
            plugin,
            method::PLUGIN_CALL,
            serde_json::to_value(request).ok()?,
            deadline,
        )
    }

    fn command(
        &self,
        plugin: &str,
        name: &str,
        args: &[String],
        tty: bool,
        deadline: Duration,
    ) -> Option<Result<(i32, Vec<String>), PluginError>> {
        let request = PluginCommand {
            plugin: plugin.to_owned(),
            name: name.to_owned(),
            args: args.to_vec(),
            tty,
            deadline_ms: deadline.as_millis() as u64,
        };
        let answer = self.ask(
            plugin,
            method::PLUGIN_COMMAND,
            serde_json::to_value(request).ok()?,
            deadline,
        )?;
        Some(answer.and_then(|value| {
            serde_json::from_value::<PluginCommandResult>(value)
                .map(|r| (r.code, r.output))
                .map_err(|e| PluginError::failed(plugin, e.to_string()))
        }))
    }
}

type Invalidated = Box<dyn Fn(&str, &str) + Send + Sync>;
type Deployed = Box<dyn Fn(&Value) + Send + Sync>;

/// What a client does for the plugins it runs itself.
pub struct LocalServices {
    dir: StateDir,
    invalidated: OnceLock<Invalidated>,
    deployed: OnceLock<Deployed>,
}

impl LocalServices {
    pub fn new(dir: StateDir) -> LocalServices {
        LocalServices {
            dir,
            invalidated: OnceLock::new(),
            deployed: OnceLock::new(),
        }
    }

    /// A dashboard refetches the source.
    pub fn on_invalidate(&self, then: impl Fn(&str, &str) + Send + Sync + 'static) {
        let _ = self.invalidated.set(Box::new(then));
    }

    /// Runs the `deploy` hooks, once the plugins exist.
    pub fn on_deployed(&self, then: impl Fn(&Value) + Send + Sync + 'static) {
        let _ = self.deployed.set(Box::new(then));
    }

    /// Posts to the master inbox: `kind: "plugin"`, or `"proposal"` for a memory proposal.
    pub fn post(
        dir: &StateDir,
        plugin: &str,
        kind: PostKind,
        text: &str,
        reference: Option<&str>,
    ) -> Result<(), String> {
        let now = rexomp_store::clock::SystemClock.millis();
        let random = text
            .bytes()
            .chain(plugin.bytes())
            .fold(u128::from(now) ^ 0xcbf2_9ce4_8422_2325, |hash, byte| {
                (hash ^ u128::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
        let message = InboxMessage {
            id: OpId::next(now, random, None).to_string(),
            kind: match kind {
                PostKind::Plugin => MessageKind::Plugin,
                PostKind::Proposal => MessageKind::Proposal,
            },
            from: format!("plugin:{plugin}"),
            text: text.to_owned(),
            reference: reference.map(str::to_owned),
        };
        Inbox::post(dir, &message)
            .map(drop)
            .map_err(|e| e.to_string())
    }

    pub fn read_memory(dir: &StateDir, path: &str) -> Result<String, String> {
        MemoryClient::get(dir, path, None)
            .map(|(_, text)| text)
            .map_err(|e| e.to_string())
    }
}

impl Services for LocalServices {
    fn invalidate(&self, plugin: &str, source: &str) {
        if let Some(then) = self.invalidated.get() {
            then(plugin, source);
        }
    }

    fn deployed(&self, info: &Value) {
        if let Some(then) = self.deployed.get() {
            then(info);
        }
    }

    fn post(
        &self,
        plugin: &str,
        kind: PostKind,
        text: &str,
        reference: Option<&str>,
    ) -> Result<(), String> {
        Self::post(&self.dir, plugin, kind, text, reference)
    }

    fn memory_read(&self, path: &str) -> Result<String, String> {
        Self::read_memory(&self.dir, path)
    }

    /// Next to the plugin's stderr, in `logs/plugins/<name>.log`.
    fn log(&self, plugin: &str, level: &str, message: &str) {
        let file = ClientPlugins::logs(&self.dir).join(format!("{plugin}.log"));
        if let Ok(mut log) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
        {
            let _ = writeln!(log, "[rexomp {level}] {message}");
        }
    }
}
