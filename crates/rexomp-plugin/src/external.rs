//! An external plugin (§16.6): one process, newline-delimited JSON-RPC 2.0 on stdin and stdout,
//! stderr to `logs/plugins/<name>.log`. Started on first use, at most 4 calls in flight, restarted
//! with backoff after a crash or a hang, and broken after 5 crashes in 10 minutes.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use rexomp_domain::clock::Clock;
use rexomp_exec::Process;
use serde_json::{Value, json};

use crate::api::{PluginError, PostKind, Services, Status, method};
use crate::manifest::{Manifest, MemoryAccess};
use crate::supervise::{Start, Supervisor};

/// Calls in flight per plugin.
pub const MAX_IN_FLIGHT: usize = 4;
/// After TERM, a process has this long before KILL.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);
/// The variables every plugin gets, on top of its manifest's `env`.
const BASE_ENV: [&str; 4] = ["PATH", "HOME", "LANG", "TERM"];
const SIGTERM: i32 = 15;
const SIGKILL: i32 = 9;

/// A running plugin's pipes.
pub struct Connection {
    pub input: Box<dyn Write + Send>,
    pub output: Box<dyn BufRead + Send>,
    pub pid: Option<u32>,
    /// Ends the process: called on a hang, and after `shutdown`.
    pub kill: Box<dyn Fn() + Send + Sync>,
}

/// Starts plugin processes; [`ProcessSpawner`] for real, in-memory plugins in tests.
pub trait Spawner: Send + Sync {
    fn spawn(&self, manifest: &Manifest, log: &Path) -> io::Result<Connection>;
}

pub struct ProcessSpawner;

impl ProcessSpawner {
    /// The plugin's environment: the base variables and its allowlist, nothing else.
    pub fn env(
        manifest: &Manifest,
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Vec<(String, String)> {
        BASE_ENV
            .iter()
            .map(|key| (*key).to_owned())
            .chain(manifest.permissions.env.iter().cloned())
            .filter_map(|key| lookup(&key).map(|value| (key, value)))
            .collect()
    }
}

impl Spawner for ProcessSpawner {
    fn spawn(&self, manifest: &Manifest, log: &Path) -> io::Result<Connection> {
        let (program, args) = manifest
            .command
            .split_first()
            .ok_or_else(|| io::Error::other("no command"))?;
        let dir = manifest
            .dir
            .clone()
            .ok_or_else(|| io::Error::other("no plugin directory"))?;
        if let Some(parent) = log.parent() {
            fs::create_dir_all(parent)?;
        }
        let stderr = OpenOptions::new().create(true).append(true).open(log)?;
        let mut child = Command::new(program)
            .args(args)
            .current_dir(&dir)
            .env_clear()
            .envs(Self::env(manifest, |key| std::env::var(key).ok()))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .process_group(0)
            .spawn()?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("no stdin"))?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("no stdout"))?;
        let pid = child.id();
        let child = Arc::new(Mutex::new(child));
        Ok(Connection {
            input: Box::new(input),
            output: Box::new(BufReader::new(output)),
            pid: Some(pid),
            kill: Box::new(move || {
                // TERM now, KILL later if it lingers: never waited on by the caller.
                let _ = Process::signal_group(pid, SIGTERM);
                let child = Arc::clone(&child);
                thread::spawn(move || Self::reap(&child, pid));
            }),
        })
    }
}

impl ProcessSpawner {
    /// Waits for the process to go after TERM, and KILLs it past the grace period.
    fn reap(child: &Mutex<Child>, pid: u32) {
        let start = Instant::now();
        while start.elapsed() < SHUTDOWN_GRACE {
            let exited = child
                .lock()
                .map(|mut c| c.try_wait().ok().flatten().is_some())
                .unwrap_or(true);
            if exited {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = Process::signal_group(pid, SIGKILL);
        if let Ok(mut child) = child.lock() {
            let _ = child.wait();
        }
    }
}

type Reply = Result<Value, PluginError>;

struct Pending {
    reply: Sender<Reply>,
    /// Its caller gave up; the slot stays taken until the plugin answers or dies.
    abandoned: bool,
}

struct Live {
    generation: u64,
    input: Box<dyn Write + Send>,
    pending: HashMap<u64, Pending>,
    next_id: u64,
    pid: Option<u32>,
    kill: Box<dyn Fn() + Send + Sync>,
    ready: bool,
    /// Where `command/output` goes while a command runs.
    output: Option<Sender<String>>,
}

#[derive(Default)]
struct Inner {
    live: Option<Live>,
    supervisor: Supervisor,
    generation: u64,
    last_error: Option<String>,
}

struct Shared {
    name: String,
    memory: MemoryAccess,
    inner: Mutex<Inner>,
    changed: Condvar,
    services: Arc<dyn Services>,
    clock: Arc<dyn Clock>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The process `generation` died or hung: fail its calls and start the backoff.
    fn lost(&self, inner: &mut Inner, generation: u64, why: &str) {
        let Some(live) = inner.live.take_if(|live| live.generation == generation) else {
            return;
        };
        (live.kill)();
        // Recorded at the crash, before a caller can see it fail and move on (or move the clock).
        inner.supervisor.crashed(self.clock.now());
        inner.last_error = Some(why.to_owned());
        for (_, pending) in live.pending {
            let _ = pending.reply.send(Err(PluginError::Crashed {
                plugin: self.name.clone(),
                detail: Some(why.to_owned()),
            }));
        }
        self.services
            .log(&self.name, "error", &format!("plugin {why}"));
        self.changed.notify_all();
    }

    fn write(live: &mut Live, message: &Value) -> io::Result<()> {
        let mut line = message.to_string();
        line.push('\n');
        live.input.write_all(line.as_bytes())?;
        live.input.flush()
    }

    /// Reads the plugin's stdout until it closes.
    fn read(self: &Arc<Self>, generation: u64, output: Box<dyn BufRead + Send>) {
        for line in output.lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                self.services
                    .log(&self.name, "warn", &format!("not JSON-RPC: {line}"));
                continue;
            };
            match (
                message.get("method").and_then(Value::as_str),
                message.get("id"),
            ) {
                (Some(method), Some(id)) => self.answer(generation, id.clone(), method, &message),
                (Some(method), None) => self.notification(generation, method, &message),
                (None, Some(id)) => self.reply(generation, id, &message),
                (None, None) => {}
            }
        }
        let mut inner = self.lock();
        self.lost(&mut inner, generation, "exited");
    }

    fn reply(&self, generation: u64, id: &Value, message: &Value) {
        let Some(id) = id.as_u64() else { return };
        let mut inner = self.lock();
        let Some(live) = inner.live.as_mut().filter(|l| l.generation == generation) else {
            return;
        };
        if let Some(pending) = live.pending.remove(&id) {
            let reply = match message.get("error") {
                Some(error) if !error.is_null() => Err(PluginError::failed(
                    &self.name,
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("error")
                        .to_owned(),
                )),
                _ => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = pending.reply.send(reply);
        }
        self.changed.notify_all();
    }

    /// The plugin asks the core: `memory/read` and `memory/propose`, as its manifest allows.
    fn answer(&self, generation: u64, id: Value, method: &str, message: &Value) {
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
        let result = match (method, self.memory) {
            (method::MEMORY_READ, MemoryAccess::Read | MemoryAccess::Propose) => self
                .services
                .memory_read(text("path"))
                .map(|t| json!({ "text": t })),
            (method::MEMORY_PROPOSE, MemoryAccess::Propose) => self
                .services
                .post(&self.name, PostKind::Proposal, text("text"), None)
                .map(|()| json!({ "ok": true })),
            (method::MEMORY_READ | method::MEMORY_PROPOSE, _) => {
                Err(format!("{method}: not allowed by permissions.memory"))
            }
            _ => Err(format!("{method}: unknown method")),
        };
        let message = match result {
            Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err(error) => {
                json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": error } })
            }
        };
        let mut inner = self.lock();
        if let Some(live) = inner.live.as_mut().filter(|l| l.generation == generation) {
            let _ = Self::write(live, &message);
        }
    }

    fn notification(&self, generation: u64, method: &str, message: &Value) {
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
        match method {
            method::COMMAND_OUTPUT => {
                let inner = self.lock();
                if let Some(out) = inner
                    .live
                    .as_ref()
                    .filter(|l| l.generation == generation)
                    .and_then(|l| l.output.as_ref())
                {
                    let _ = out.send(text("text").to_owned());
                }
            }
            method::DATA_INVALIDATE => self.services.invalidate(&self.name, text("source")),
            method::INBOX_POST => {
                let reference = params.get("ref").and_then(Value::as_str);
                if let Err(error) =
                    self.services
                        .post(&self.name, PostKind::Plugin, text("text"), reference)
                {
                    self.services.log(&self.name, "warn", &error);
                }
            }
            method::LOG => {
                let level = params
                    .get("level")
                    .and_then(Value::as_str)
                    .unwrap_or("info");
                self.services.log(&self.name, level, text("msg"));
            }
            other => self.services.event(&self.name, other, &params),
        }
    }
}

pub struct External {
    manifest: Manifest,
    init: Value,
    log: PathBuf,
    spawner: Arc<dyn Spawner>,
    shared: Arc<Shared>,
    /// One command at a time: their output has no call id.
    command: Mutex<()>,
}

impl External {
    pub fn new(
        manifest: Manifest,
        init: Value,
        log: PathBuf,
        spawner: Arc<dyn Spawner>,
        services: Arc<dyn Services>,
        clock: Arc<dyn Clock>,
    ) -> External {
        External {
            shared: Arc::new(Shared {
                name: manifest.name.clone(),
                memory: manifest.permissions.memory,
                inner: Mutex::new(Inner::default()),
                changed: Condvar::new(),
                services,
                clock,
            }),
            manifest,
            init,
            log,
            spawner,
            command: Mutex::new(()),
        }
    }

    fn name(&self) -> &str {
        &self.manifest.name
    }

    /// Waits for a free slot on a ready process, starting one when none runs.
    fn slot(&self, deadline: Instant) -> Result<MutexGuard<'_, Inner>, PluginError> {
        let shared = &self.shared;
        let mut inner = shared.lock();
        loop {
            match inner.live.as_ref() {
                None => {
                    match inner.supervisor.may_start(shared.clock.now()) {
                        Start::Go => {}
                        Start::Wait(left) => {
                            return Err(PluginError::Restarting {
                                plugin: self.name().to_owned(),
                                in_ms: left.as_millis() as u64,
                            });
                        }
                        Start::Broken => return Err(PluginError::Broken(self.name().to_owned())),
                    }
                    inner = self.start(inner)?;
                    continue;
                }
                Some(live) if live.ready && live.pending.len() < MAX_IN_FLIGHT => return Ok(inner),
                Some(live) if live.ready && live.pending.values().all(|p| p.abandoned) => {
                    // Every slot is held by a call nobody waits for: the plugin hangs.
                    let generation = live.generation;
                    shared.lost(&mut inner, generation, "hung");
                    return Err(PluginError::Crashed {
                        plugin: self.name().to_owned(),
                        detail: Some("hung".to_owned()),
                    });
                }
                Some(_) => {}
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(PluginError::Busy {
                    plugin: self.name().to_owned(),
                });
            }
            inner = shared
                .changed
                .wait_timeout(inner, left)
                .map(|(guard, _)| guard)
                .unwrap_or_else(|poisoned| poisoned.into_inner().0);
        }
    }

    /// Spawns the process and runs `initialize`; the lock is released while it answers.
    fn start<'a>(
        &'a self,
        mut inner: MutexGuard<'a, Inner>,
    ) -> Result<MutexGuard<'a, Inner>, PluginError> {
        let shared = &self.shared;
        inner.generation += 1;
        let generation = inner.generation;
        let connection = match self.spawner.spawn(&self.manifest, &self.log) {
            Ok(connection) => connection,
            Err(error) => {
                inner.supervisor.crashed(shared.clock.now());
                inner.last_error = Some(format!("cannot start: {error}"));
                return Err(PluginError::Crashed {
                    plugin: self.name().to_owned(),
                    detail: Some(format!("cannot start: {error}")),
                });
            }
        };
        inner.live = Some(Live {
            generation,
            input: connection.input,
            pending: HashMap::new(),
            next_id: 1,
            pid: connection.pid,
            kill: connection.kill,
            ready: false,
            output: None,
        });
        let reader = Arc::clone(shared);
        let output = connection.output;
        thread::spawn(move || reader.read(generation, output));
        let rx = self.send(&mut inner, method::INITIALIZE, self.init.clone())?;
        drop(inner);
        let timeout = self.manifest.timeouts.initialize();
        let result = Self::wait(self.name(), &rx, timeout);
        let mut inner = shared.lock();
        match result {
            Ok(_) => {
                if let Some(live) = inner.live.as_mut().filter(|l| l.generation == generation) {
                    live.ready = true;
                }
                shared.changed.notify_all();
            }
            Err(error) => {
                shared.lost(
                    &mut inner,
                    generation,
                    &format!("initialize failed: {error}"),
                );
                return Err(error);
            }
        }
        Ok(inner)
    }

    fn send(
        &self,
        inner: &mut Inner,
        method: &str,
        params: Value,
    ) -> Result<Receiver<Reply>, PluginError> {
        let live = inner.live.as_mut().ok_or_else(|| PluginError::Crashed {
            plugin: self.name().to_owned(),
            detail: None,
        })?;
        let id = live.next_id;
        live.next_id += 1;
        let (tx, rx) = mpsc::channel();
        live.pending.insert(
            id,
            Pending {
                reply: tx,
                abandoned: false,
            },
        );
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        if let Err(error) = Shared::write(live, &message) {
            let generation = live.generation;
            self.shared
                .lost(inner, generation, &format!("stdin closed: {error}"));
            return Err(PluginError::Crashed {
                plugin: self.name().to_owned(),
                detail: Some(error.to_string()),
            });
        }
        Ok(rx)
    }

    fn wait(name: &str, rx: &Receiver<Reply>, timeout: Duration) -> Reply {
        match rx.recv_timeout(timeout) {
            Ok(reply) => reply,
            Err(RecvTimeoutError::Timeout) => Err(PluginError::Timeout {
                plugin: name.to_owned(),
                ms: timeout.as_millis() as u64,
            }),
            Err(RecvTimeoutError::Disconnected) => Err(PluginError::Crashed {
                plugin: name.to_owned(),
                detail: None,
            }),
        }
    }

    /// Marks the call abandoned after a timeout, so a hung plugin is detected by its full slots.
    fn abandon(&self, rx_id: Option<u64>, generation: u64) {
        let mut inner = self.shared.lock();
        if let (Some(id), Some(live)) = (
            rx_id,
            inner.live.as_mut().filter(|l| l.generation == generation),
        ) && let Some(pending) = live.pending.get_mut(&id)
        {
            pending.abandoned = true;
        }
    }

    fn request(&self, method: &str, params: Value, timeout: Duration) -> Reply {
        let deadline = Instant::now() + timeout;
        let mut inner = self.slot(deadline)?;
        let (generation, id) = match inner.live.as_ref() {
            Some(live) => (live.generation, live.next_id),
            None => {
                return Err(PluginError::Crashed {
                    plugin: self.name().to_owned(),
                    detail: None,
                });
            }
        };
        let rx = self.send(&mut inner, method, params)?;
        drop(inner);
        let left = deadline.saturating_duration_since(Instant::now());
        let result = Self::wait(self.name(), &rx, left);
        match &result {
            Err(PluginError::Timeout { .. }) => self.abandon(Some(id), generation),
            Ok(_) => self.shared.lock().supervisor.healthy(),
            Err(_) => {}
        }
        result
    }
}

impl crate::api::Plugin for External {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn call(&self, method: &str, params: Value, deadline: Duration) -> Result<Value, PluginError> {
        self.request(method, params, deadline)
    }

    fn command(
        &self,
        name: &str,
        args: &[String],
        tty: bool,
        deadline: Duration,
        out: &mut dyn FnMut(&str),
    ) -> Result<i32, PluginError> {
        let _one = self
            .command
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (tx, rx) = mpsc::channel();
        let started = Instant::now();
        let set_output = |output: Option<Sender<String>>| {
            if let Some(live) = self.shared.lock().live.as_mut() {
                live.output = output;
            }
        };
        let request = {
            let deadline_at = started + deadline;
            let mut inner = self.slot(deadline_at)?;
            if let Some(live) = inner.live.as_mut() {
                live.output = Some(tx);
            }
            let id = inner.live.as_ref().map(|l| (l.generation, l.next_id));
            let rx = self.send(
                &mut inner,
                method::COMMAND_RUN,
                json!({ "name": name, "args": args, "tty": tty }),
            )?;
            (rx, id)
        };
        let (reply, id) = request;
        let result = loop {
            while let Ok(text) = rx.try_recv() {
                out(&text);
            }
            let left = deadline.saturating_sub(started.elapsed());
            match reply.recv_timeout(left.min(Duration::from_millis(50))) {
                Ok(result) => break result,
                Err(RecvTimeoutError::Timeout) if !left.is_zero() => {}
                Err(RecvTimeoutError::Timeout) => {
                    if let Some((generation, id)) = id {
                        self.abandon(Some(id), generation);
                    }
                    break Err(PluginError::Timeout {
                        plugin: self.name().to_owned(),
                        ms: deadline.as_millis() as u64,
                    });
                }
                Err(RecvTimeoutError::Disconnected) => {
                    break Err(PluginError::Crashed {
                        plugin: self.name().to_owned(),
                        detail: None,
                    });
                }
            }
        };
        while let Ok(text) = rx.try_recv() {
            out(&text);
        }
        set_output(None);
        let value = result?;
        Ok(value
            .get("code")
            .and_then(Value::as_i64)
            .and_then(|c| i32::try_from(c).ok())
            .unwrap_or(0))
    }

    fn notify(&self, method: &str, params: Value) {
        let mut inner = self.shared.lock();
        if let Some(live) = inner.live.as_mut().filter(|l| l.ready) {
            let _ = Shared::write(
                live,
                &json!({ "jsonrpc": "2.0", "method": method, "params": params }),
            );
        }
    }

    fn start(&self) -> Result<(), PluginError> {
        self.slot(Instant::now() + self.manifest.timeouts.initialize())
            .map(drop)
    }

    fn pid(&self) -> Option<u32> {
        self.shared.lock().live.as_ref().and_then(|l| l.pid)
    }

    fn status(&self) -> Status {
        let inner = self.shared.lock();
        Status {
            running: inner.live.is_some(),
            pid: inner.live.as_ref().and_then(|l| l.pid),
            crashes: inner.supervisor.crashes(),
            broken: inner.supervisor.broken(),
            last_error: inner.last_error.clone(),
        }
    }

    /// `shutdown` within `grace`, then `exit`, then TERM (and KILL later, in the background).
    fn shutdown(&self, grace: Duration) {
        let rx = {
            let mut inner = self.shared.lock();
            if inner.live.as_ref().is_none_or(|l| !l.ready) {
                if let Some(live) = inner.live.take() {
                    (live.kill)();
                }
                return;
            }
            self.send(&mut inner, method::SHUTDOWN, Value::Null).ok()
        };
        if let Some(rx) = rx {
            let _ = rx.recv_timeout(grace);
        }
        let mut inner = self.shared.lock();
        if let Some(mut live) = inner.live.take() {
            let _ = Shared::write(
                &mut live,
                &json!({ "jsonrpc": "2.0", "method": method::EXIT }),
            );
            (live.kill)();
        }
    }
}

impl Drop for External {
    fn drop(&mut self) {
        let mut inner = self.shared.lock();
        if let Some(live) = inner.live.take() {
            (live.kill)();
        }
    }
}

#[cfg(test)]
mod tests;
