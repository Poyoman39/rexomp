use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use rexomp_domain::clock::Clock;
use serde_json::{Value, json};

use super::{Plugins, Setup};
use crate::api::{Consent, Context, NoServices, Plugin, PluginError};
use crate::catalog::Catalog;
use crate::external::{Connection, Spawner};
use crate::manifest::{Hook, Manifest};

struct Counting(AtomicUsize);

impl Spawner for Counting {
    fn spawn(&self, _: &Manifest, _: &Path) -> std::io::Result<Connection> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(std::io::Error::other("not in tests"))
    }
}

struct Epoch;

impl Clock for Epoch {
    fn now(&self) -> SystemTime {
        SystemTime::UNIX_EPOCH
    }
}

fn context(tmp: &Path) -> Context {
    Context {
        project: "demo".to_owned(),
        root: tmp.join("demo"),
        state: tmp.join("state"),
        config: tmp.join("config"),
        worktrees: None,
        agents: Vec::new(),
    }
}

fn setup(tmp: &Path, enabled: &[&str], spawner: Arc<Counting>) -> Setup {
    Setup {
        enabled: enabled.iter().map(|s| (*s).to_owned()).collect(),
        catalog: Catalog::discover(&tmp.join("config/plugins")),
        configs: BTreeMap::new(),
        context: context(tmp),
        services: Arc::new(NoServices),
        clock: Arc::new(Epoch),
        spawner,
        logs: tmp.join("logs"),
        route: None,
    }
}

fn install(tmp: &Path, name: &str, manifest: &str) -> PathBuf {
    let dir = tmp.join("config/plugins").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plugin.toml"), manifest).unwrap();
    dir
}

#[test]
fn a_disabled_plugin_has_no_process_and_says_so() {
    let tmp = tempfile::tempdir().unwrap();
    install(
        tmp.path(),
        "deploy-panel",
        "name = \"deploy-panel\"\nversion = \"1\"\napi = 1\ncommand = [\"python3\", \"plugin.py\"]\ncontributes = [\"data\"]\n",
    );
    let spawner = Arc::new(Counting(AtomicUsize::new(0)));
    let plugins = Plugins::new(setup(
        tmp.path(),
        &["scripts", "nope"],
        Arc::clone(&spawner),
    ));
    plugins.start_eager();
    assert!(matches!(
        plugins.fetch("deploy-panel", "pending", Value::Null),
        Err(PluginError::Disabled(_))
    ));
    assert!(matches!(plugins.get("nope"), Err(PluginError::Unknown(_))));
    assert_eq!(
        plugins.problems(),
        [("nope".to_owned(), "not installed".to_owned())]
    );
    assert_eq!(spawner.0.load(Ordering::SeqCst), 0);

    let plugins = Plugins::new(setup(tmp.path(), &["deploy-panel"], Arc::clone(&spawner)));
    assert_eq!(spawner.0.load(Ordering::SeqCst), 0, "enabled, still lazy");
    plugins.start_eager();
    assert_eq!(
        spawner.0.load(Ordering::SeqCst),
        1,
        "a source starts with the core"
    );
}

type Answer = Box<dyn Fn(&str) -> Result<Value, PluginError> + Send + Sync>;

/// An in-process plugin answering hooks and actions as scripted.
struct Scripted {
    manifest: Manifest,
    answer: Answer,
    calls: Arc<Mutex<Vec<String>>>,
}

impl Plugin for Scripted {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn call(&self, method: &str, _: Value, _: Duration) -> Result<Value, PluginError> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("{} {method}", self.manifest.name));
        (self.answer)(method)
    }
}

fn scripted(
    name: &str,
    extra: &str,
    calls: &Arc<Mutex<Vec<String>>>,
    answer: impl Fn(&str) -> Result<Value, PluginError> + Send + Sync + 'static,
) -> Arc<dyn Plugin> {
    Arc::new(Scripted {
        manifest: Manifest::parse(&format!(
            "name = \"{name}\"\nversion = \"1\"\napi = 1\ncommand = [\"x\"]\n{extra}"
        ))
        .unwrap(),
        answer: Box::new(answer),
        calls: Arc::clone(calls),
    })
}

fn plugins_of(plugins: Vec<Arc<dyn Plugin>>) -> Plugins {
    Plugins::of(plugins)
}

const PRE_WRAP: &str = "contributes = [\"hook\"]\nhooks = [\"pre_wrap\", \"post_wrap\"]\n";

#[test]
fn pre_hooks_skip_failures_unless_required_and_stop_at_a_veto() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let timeout = |_: &str| {
        Err(PluginError::Timeout {
            plugin: "a".to_owned(),
            ms: 5000,
        })
    };
    let plugins = plugins_of(vec![
        scripted("a", PRE_WRAP, &calls, timeout),
        scripted("b", PRE_WRAP, &calls, |_| {
            Ok(json!({ "notes": ["linked ENG-1"] }))
        }),
        scripted("c", PRE_WRAP, &calls, |_| {
            Ok(json!({ "veto": "ticket not in review", "guide": "move it first" }))
        }),
        scripted("d", PRE_WRAP, &calls, |_| Ok(Value::Null)),
    ]);
    let report = plugins.hooks(Hook::PreWrap, &json!({}));
    assert_eq!(
        report.veto,
        Some((
            "c".to_owned(),
            "ticket not in review".to_owned(),
            Some("move it first".to_owned())
        ))
    );
    assert_eq!(report.notes, ["b: linked ENG-1"]);
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    assert!(
        !calls.lock().unwrap().iter().any(|c| c.starts_with('d')),
        "hooks after a veto do not run"
    );

    let required = format!("{PRE_WRAP}required_hooks = [\"pre_wrap\"]\n");
    let plugins = plugins_of(vec![scripted("a", &required, &calls, timeout)]);
    let report = plugins.hooks(Hook::PreWrap, &json!({}));
    assert!(
        report
            .veto
            .unwrap()
            .1
            .starts_with("required pre_wrap hook failed")
    );
}

#[test]
fn a_failed_post_hook_is_reported_and_the_others_still_run() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let plugins = plugins_of(vec![
        scripted("a", PRE_WRAP, &calls, |_| {
            Err(PluginError::failed("a", "boom"))
        }),
        scripted("b", PRE_WRAP, &calls, |_| Ok(Value::Null)),
    ]);
    let report = plugins.hooks(Hook::PostWrap, &json!({}));
    assert_eq!(report.failed, ["post_wrap hook failed: a: boom"]);
    assert_eq!(report.veto, None);
    assert_eq!(
        *calls.lock().unwrap(),
        ["a hook/postWrap", "b hook/postWrap"]
    );
}

#[test]
fn actions_need_consent_when_the_manifest_or_the_action_asks() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let answer = |method: &str| match method {
        "action/list" => Ok(json!([
            { "id": "done", "label": "Done" },
            { "id": "deploy", "label": "Deploy", "confirm": true }
        ])),
        _ => Ok(json!({ "ok": true })),
    };
    let lenient = "contributes = [\"action\"]\n[permissions]\nconfirm_actions = false\n";
    let plugins = plugins_of(vec![
        scripted("lenient", lenient, &calls, answer),
        scripted("strict", "contributes = [\"action\"]\n", &calls, answer),
    ]);
    assert!(
        plugins
            .invoke("lenient", "done", Value::Null, Consent::None)
            .is_ok()
    );
    for (name, action) in [("lenient", "deploy"), ("strict", "done")] {
        assert!(matches!(
            plugins.invoke(name, action, Value::Null, Consent::None),
            Err(PluginError::Refused(_))
        ));
    }
    assert!(
        plugins
            .invoke("strict", "done", Value::Null, Consent::Tty)
            .is_ok()
    );
}

/// A core that is up or down.
struct Core {
    up: std::sync::atomic::AtomicBool,
    calls: AtomicUsize,
}

impl crate::api::Route for Core {
    fn call(&self, _: &str, _: &str, _: &Value, _: Duration) -> Option<Result<Value, PluginError>> {
        self.up.load(Ordering::SeqCst).then(|| {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(json!({ "items": [] }))
        })
    }

    fn command(
        &self,
        _: &str,
        _: &str,
        _: &[String],
        _: bool,
        _: Duration,
    ) -> Option<Result<(i32, Vec<String>), PluginError>> {
        None
    }
}

#[test]
fn clients_use_the_core_and_run_the_plugin_themselves_only_while_it_is_down() {
    let tmp = tempfile::tempdir().unwrap();
    install(
        tmp.path(),
        "deploy-panel",
        "name = \"deploy-panel\"\nversion = \"1\"\napi = 1\ncommand = [\"x\"]\ncontributes = [\"data\"]\n",
    );
    let spawner = Arc::new(Counting(AtomicUsize::new(0)));
    let core = Arc::new(Core {
        up: std::sync::atomic::AtomicBool::new(true),
        calls: AtomicUsize::new(0),
    });
    let mut setup = setup(tmp.path(), &["deploy-panel"], Arc::clone(&spawner));
    setup.route = Some(Arc::clone(&core) as Arc<dyn crate::api::Route>);
    let plugins = Plugins::new(setup);
    assert!(
        plugins
            .fetch("deploy-panel", "pending", Value::Null)
            .is_ok()
    );
    assert_eq!(
        (
            core.calls.load(Ordering::SeqCst),
            spawner.0.load(Ordering::SeqCst)
        ),
        (1, 0)
    );
    core.up.store(false, Ordering::SeqCst);
    assert!(
        plugins
            .fetch("deploy-panel", "pending", Value::Null)
            .is_err()
    );
    assert_eq!(
        spawner.0.load(Ordering::SeqCst),
        1,
        "the core is down: started here"
    );
}
