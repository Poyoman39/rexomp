use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;

use rexomp_client::plugins::CoreRoute;
use rexomp_plugin::api::{Context, NoServices, Route, Services};
use rexomp_plugin::catalog::Catalog;
use rexomp_plugin::external::{Connection, Spawner};
use rexomp_plugin::host::{Plugins, Setup};
use rexomp_plugin::manifest::Manifest;
use rexomp_store::clock::SystemClock;
use rexomp_store::paths::StateDir;
use serde_json::{Value, json};

use super::Hosting;
use crate::server::{Hub, Server};

/// Plugin processes as threads that answer every call; counts how many were started.
#[derive(Default)]
struct Threads(AtomicUsize);

impl Spawner for Threads {
    fn spawn(&self, _: &Manifest, _: &Path) -> std::io::Result<Connection> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let (here, there) = UnixStream::pair()?;
        let mut out = there.try_clone()?;
        thread::spawn(move || {
            for line in BufReader::new(there).lines() {
                let Ok(line) = line else { break };
                let message: Value = serde_json::from_str(&line).unwrap_or_default();
                if let Some(id) = message.get("id") {
                    let reply =
                        json!({ "jsonrpc": "2.0", "id": id, "result": { "items": [{ "n": 1 }] } });
                    let _ = writeln!(out, "{reply}");
                }
            }
        });
        let kill = here.try_clone()?;
        Ok(Connection {
            input: Box::new(here.try_clone()?),
            output: Box::new(BufReader::new(here)),
            pid: None,
            kill: Box::new(move || {
                let _ = kill.shutdown(std::net::Shutdown::Both);
            }),
        })
    }
}

fn setup(
    base: &Path,
    services: Arc<dyn Services>,
    spawner: Arc<Threads>,
    route: Option<Arc<dyn Route>>,
) -> Setup {
    Setup {
        enabled: vec!["deploy-panel".to_owned()],
        catalog: Catalog::discover(&base.join("config/plugins")),
        configs: Default::default(),
        context: Context {
            project: "demo".to_owned(),
            root: base.join("demo"),
            state: base.join("state"),
            config: base.join("config"),
            worktrees: None,
            agents: Vec::new(),
        },
        services,
        clock: Arc::new(SystemClock),
        spawner,
        logs: base.join("logs"),
        route,
    }
}

#[test]
fn two_dashboards_share_one_process_and_run_it_themselves_when_the_core_is_gone() {
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().to_owned();
    let plugin = base.join("config/plugins/deploy-panel");
    std::fs::create_dir_all(&plugin).unwrap();
    std::fs::write(
        plugin.join("plugin.toml"),
        "name = \"deploy-panel\"\nversion = \"1\"\napi = 1\ncommand = [\"x\"]\ncontributes = [\"data\"]\n",
    )
    .unwrap();
    let dir = StateDir::new(base.join("state"));
    dir.create().unwrap();
    let in_core = Arc::new(Threads::default());
    let hub = Arc::new(Hub::default());
    let make = {
        let (base, spawner) = (base.clone(), Arc::clone(&in_core));
        Box::new(move |services: Arc<dyn Services>| {
            Plugins::new(setup(&base, services, Arc::clone(&spawner), None))
        })
    };
    let hosting = Hosting::new(Arc::clone(&hub), dir.clone(), Some(make));
    hosting.reload();
    let (events, _) = mpsc::channel();
    Arc::new(Server {
        dir: dir.clone(),
        hub,
        events,
        locate: Box::new(|_| None),
        plugins: Arc::clone(&hosting),
    })
    .start()
    .unwrap();

    let in_dashboards = Arc::new(Threads::default());
    let dashboard = || {
        Plugins::new(setup(
            &base,
            Arc::new(NoServices),
            Arc::clone(&in_dashboards),
            Some(Arc::new(CoreRoute::new(&dir))),
        ))
    };
    let (master, work) = (dashboard(), dashboard());
    for plugins in [&master, &work] {
        let data = plugins
            .fetch("deploy-panel", "pending", Value::Null)
            .unwrap();
        assert_eq!(data["items"][0]["n"], 1);
    }
    assert_eq!(in_core.0.load(Ordering::SeqCst), 1, "one process for both");
    assert_eq!(in_dashboards.0.load(Ordering::SeqCst), 0);

    // The core is gone: its socket with it.
    std::fs::remove_file(dir.socket()).unwrap();
    assert!(master.fetch("deploy-panel", "pending", Value::Null).is_ok());
    assert_eq!(
        in_dashboards.0.load(Ordering::SeqCst),
        1,
        "run here meanwhile"
    );
    hosting.shutdown();
}
