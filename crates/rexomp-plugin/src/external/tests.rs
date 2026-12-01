use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime};

use rexomp_domain::clock::Clock;
use serde_json::{Value, json};

use super::{Connection, External, Spawner};
use crate::api::{Plugin, PluginError, PostKind, Services};
use crate::manifest::Manifest;

/// What the in-memory plugin does with a call.
enum Act {
    Reply(Value),
    /// Never answers: a hang.
    Silent,
    /// Closes its pipes: a crash.
    Exit,
}

type Script = dyn Fn(&str, &Value) -> Act + Send + Sync;

/// Plugins as threads on socket pairs: no process, no timer.
struct Fake {
    script: Arc<Script>,
    spawned: AtomicUsize,
}

impl Spawner for Fake {
    fn spawn(&self, _: &Manifest, _: &std::path::Path) -> std::io::Result<Connection> {
        self.spawned.fetch_add(1, Ordering::SeqCst);
        let (core, plugin) = UnixStream::pair()?;
        let script = Arc::clone(&self.script);
        let mut out = plugin.try_clone()?;
        thread::spawn(move || {
            for line in BufReader::new(plugin).lines() {
                let Ok(line) = line else { break };
                let message: Value = serde_json::from_str(&line).unwrap_or_default();
                let method = message["method"].as_str().unwrap_or_default().to_owned();
                let Some(id) = message.get("id").cloned() else {
                    continue;
                };
                let act = if method == "initialize" {
                    Act::Reply(json!({ "capabilities": {} }))
                } else {
                    script(&method, &message["params"])
                };
                match act {
                    Act::Reply(result) => {
                        if method == "command/run" {
                            let _ = writeln!(
                                out,
                                "{}",
                                json!({ "jsonrpc": "2.0", "method": "command/output", "params": { "text": "hello" } })
                            );
                        }
                        if method == "action/invoke" {
                            let _ = writeln!(
                                out,
                                "{}",
                                json!({ "jsonrpc": "2.0", "method": "data/invalidate", "params": { "source": "todos" } })
                            );
                        }
                        let _ = writeln!(
                            out,
                            "{}",
                            json!({ "jsonrpc": "2.0", "id": id, "result": result })
                        );
                    }
                    Act::Silent => {}
                    Act::Exit => {
                        let _ = out.shutdown(std::net::Shutdown::Both);
                        break;
                    }
                }
            }
        });
        let input = core.try_clone()?;
        let kill = core.try_clone()?;
        Ok(Connection {
            input: Box::new(input),
            output: Box::new(BufReader::new(core)),
            pid: None,
            kill: Box::new(move || {
                let _ = kill.shutdown(std::net::Shutdown::Both);
            }),
        })
    }
}

struct Clock0(Mutex<SystemTime>);

impl Clock for Clock0 {
    fn now(&self) -> SystemTime {
        *self.0.lock().unwrap()
    }
}

impl Clock0 {
    fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }
}

#[derive(Default)]
struct Recorder(Mutex<Vec<String>>);

impl Services for Recorder {
    fn invalidate(&self, plugin: &str, source: &str) {
        self.0
            .lock()
            .unwrap()
            .push(format!("invalidate {plugin}/{source}"));
    }
    fn post(
        &self,
        plugin: &str,
        kind: PostKind,
        text: &str,
        _: Option<&str>,
    ) -> Result<(), String> {
        self.0
            .lock()
            .unwrap()
            .push(format!("post {plugin} {kind:?} {text}"));
        Ok(())
    }
    fn memory_read(&self, path: &str) -> Result<String, String> {
        Ok(format!("text of {path}"))
    }
    fn log(&self, _: &str, _: &str, _: &str) {}
}

struct World {
    plugin: External,
    fake: Arc<Fake>,
    clock: Arc<Clock0>,
    services: Arc<Recorder>,
}

fn world(script: impl Fn(&str, &Value) -> Act + Send + Sync + 'static) -> World {
    let fake = Arc::new(Fake {
        script: Arc::new(script),
        spawned: AtomicUsize::new(0),
    });
    let clock = Arc::new(Clock0(Mutex::new(SystemTime::UNIX_EPOCH)));
    let services = Arc::new(Recorder::default());
    let manifest = Manifest::parse(
        "name = \"demo\"\nversion = \"1\"\napi = 1\ncommand = [\"x\"]\ncontributes = [\"data\", \"action\", \"command\"]\n",
    )
    .unwrap();
    World {
        plugin: External::new(
            manifest,
            json!({}),
            std::env::temp_dir().join("rexomp-plugin-test.log"),
            Arc::clone(&fake) as Arc<dyn Spawner>,
            Arc::clone(&services) as Arc<dyn Services>,
            Arc::clone(&clock) as Arc<dyn Clock>,
        ),
        fake,
        clock,
        services,
    }
}

const LONG: Duration = Duration::from_secs(10);

#[test]
fn starts_on_first_use_and_answers_calls_and_notifications() {
    let w = world(|method, params| match method {
        "data/fetch" => Act::Reply(json!({ "items": [{ "source": params["source"] }] })),
        _ => Act::Reply(json!({ "ok": true })),
    });
    assert_eq!(
        w.fake.spawned.load(Ordering::SeqCst),
        0,
        "nothing runs before a use"
    );
    let data = w
        .plugin
        .call("data/fetch", json!({ "source": "pending" }), LONG)
        .unwrap();
    assert_eq!(data["items"][0]["source"], "pending");
    w.plugin
        .call("action/invoke", json!({ "id": "done" }), LONG)
        .unwrap();
    let mut out = Vec::new();
    let code = w
        .plugin
        .command("refresh", &[], false, LONG, &mut |t| out.push(t.to_owned()))
        .unwrap();
    assert_eq!((code, out), (0, vec!["hello".to_owned()]));
    assert_eq!(w.fake.spawned.load(Ordering::SeqCst), 1);
    // The notification was read before the reply that follows it.
    assert_eq!(
        *w.services.0.lock().unwrap(),
        ["invalidate demo/todos".to_owned()]
    );
}

#[test]
fn a_crash_fails_the_call_then_restarts_after_its_backoff() {
    let w = world(|method, _| match method {
        "crash" => Act::Exit,
        _ => Act::Reply(json!(1)),
    });
    assert!(matches!(
        w.plugin.call("crash", Value::Null, LONG),
        Err(PluginError::Crashed { .. })
    ));
    assert!(matches!(
        w.plugin.call("ping", Value::Null, LONG),
        Err(PluginError::Restarting { in_ms: 1000, .. })
    ));
    w.clock.advance(Duration::from_secs(1));
    assert_eq!(w.plugin.call("ping", Value::Null, LONG).unwrap(), json!(1));
    assert_eq!(w.fake.spawned.load(Ordering::SeqCst), 2);
    assert_eq!(w.plugin.status().crashes, 1);
}

#[test]
fn a_slow_call_times_out_and_a_hung_plugin_is_restarted() {
    let w = world(|_, _| Act::Silent);
    for _ in 0..super::MAX_IN_FLIGHT {
        assert!(matches!(
            w.plugin.call("data/fetch", Value::Null, Duration::ZERO),
            Err(PluginError::Timeout { .. })
        ));
    }
    // Every slot waits on a call nobody wants: the plugin hangs, so it is ended.
    assert!(matches!(
        &w.plugin.call("data/fetch", Value::Null, Duration::ZERO),
        Err(PluginError::Crashed { detail: Some(d), .. }) if d == "hung"
    ));
    assert!(!w.plugin.status().running);
    w.clock.advance(Duration::from_secs(1));
    assert!(matches!(
        w.plugin.call("data/fetch", Value::Null, Duration::ZERO),
        Err(PluginError::Timeout { .. })
    ));
    assert_eq!(w.fake.spawned.load(Ordering::SeqCst), 2);
}

#[test]
fn five_crashes_break_the_plugin() {
    let w = world(|_, _| Act::Exit);
    for _ in 0..5 {
        assert!(matches!(
            w.plugin.call("x", Value::Null, LONG),
            Err(PluginError::Crashed { .. })
        ));
        w.clock.advance(Duration::from_secs(60));
    }
    assert!(matches!(
        w.plugin.call("x", Value::Null, LONG),
        Err(PluginError::Broken(_))
    ));
    assert!(w.plugin.status().broken);
    assert_eq!(w.fake.spawned.load(Ordering::SeqCst), 5);
}

#[test]
fn memory_requests_follow_the_manifest_permission() {
    use crate::manifest::MemoryAccess;
    let shared = |memory| super::Shared {
        name: "demo".to_owned(),
        memory,
        inner: Mutex::new(super::Inner::default()),
        changed: std::sync::Condvar::new(),
        services: Arc::new(Recorder::default()),
        clock: Arc::new(Clock0(Mutex::new(SystemTime::UNIX_EPOCH))),
    };
    let ask = |shared: &super::Shared, method: &str| {
        let (core, mut plugin) = UnixStream::pair().unwrap();
        shared.lock().live = Some(super::Live {
            generation: 0,
            input: Box::new(core),
            pending: Default::default(),
            next_id: 1,
            pid: None,
            kill: Box::new(|| {}),
            ready: true,
            output: None,
        });
        shared.answer(
            0,
            json!(7),
            method,
            &json!({ "params": { "path": "a.md", "text": "t" } }),
        );
        drop(shared.lock().live.take());
        let mut line = String::new();
        plugin.flush().unwrap();
        BufReader::new(plugin).read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let none = shared(MemoryAccess::None);
    assert!(
        ask(&none, "memory/read")["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not allowed")
    );
    let read = shared(MemoryAccess::Read);
    assert_eq!(ask(&read, "memory/read")["result"]["text"], "text of a.md");
    assert!(ask(&read, "memory/propose")["error"].is_object());
    let propose = shared(MemoryAccess::Propose);
    assert_eq!(ask(&propose, "memory/propose")["result"]["ok"], true);
}

#[test]
fn the_environment_is_the_base_set_and_the_allowlist_only() {
    let manifest = Manifest::parse(
        "name = \"d\"\nversion = \"1\"\napi = 1\ncommand = [\"x\"]\n[permissions]\nenv = [\"DEPLOY_TOKEN\"]\n",
    )
    .unwrap();
    let env = super::ProcessSpawner::env(&manifest, |key| {
        ["PATH", "HOME", "DEPLOY_TOKEN", "AWS_SECRET"]
            .contains(&key)
            .then(|| format!("<{key}>"))
    });
    let keys: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(keys, ["PATH", "HOME", "DEPLOY_TOKEN"]);
}

#[test]
fn shutdown_ends_a_plugin_that_ignores_it_without_waiting() {
    let w = world(|_, _| Act::Silent);
    let _ = w.plugin.call("data/fetch", Value::Null, Duration::ZERO);
    assert!(w.plugin.status().running);
    w.plugin.shutdown(Duration::ZERO);
    assert!(!w.plugin.status().running);
}
