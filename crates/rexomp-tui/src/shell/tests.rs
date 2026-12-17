use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::{
    CommandRunner, Host, Reload, SourceCache, Staged, fetch, layers, render_fetched, text_sources,
};
use crate::button::Look;
use crate::dashboard::Request;
use crate::data::SourceData;
use crate::def::{CommandSource, Definitions};

struct NoHost(PathBuf);

impl Host for NoHost {
    fn builtin(&self, _: &str) -> Result<SourceData, String> {
        Err("none".to_owned())
    }
    fn every(&self, _: &str) -> Duration {
        Duration::from_secs(60)
    }
    fn request(&self, _: &Request) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn source_env(&self) -> Vec<(String, String)> {
        vec![("REXOMP_PROJECT".to_owned(), "demo".to_owned())]
    }
    fn cwd(&self, _: &str) -> PathBuf {
        self.0.clone()
    }
    fn look(&self) -> (Look, Option<String>) {
        (Look::default(), None)
    }
    fn plugins(&self) -> Vec<String> {
        Vec::new()
    }
    fn watch(&self, _: Box<dyn Fn(String) + Send + Sync>) {}
    fn get_newer_install(&self) -> Option<String> {
        None
    }
}

fn source(script: &str) -> CommandSource {
    CommandSource {
        command: vec!["sh".to_owned(), "-c".to_owned(), script.to_owned()],
        cwd: None,
        every: None,
        timeout: Some("5s".to_owned()),
        env: Vec::new(),
        shape: None,
        remove: false,
    }
}

#[test]
fn command_sources_get_the_project_env_and_report_failures() {
    let host = NoHost(std::env::temp_dir());
    let data = CommandRunner::run(
        &source(r#"printf '[{"p": "%s"}]' "$REXOMP_PROJECT""#),
        &host,
    )
    .unwrap();
    assert_eq!(data.items[0]["p"], "demo");
    assert_eq!(
        CommandRunner::run(&source("exit 3"), &host).unwrap_err(),
        "exited with 3"
    );
    assert!(
        CommandRunner::run(&source("echo nope"), &host)
            .unwrap_err()
            .starts_with("not JSON")
    );
}

#[test]
fn reload_coalesces_a_burst_and_never_overlaps_loads() {
    let t0 = Instant::now();
    let ms = |n| t0 + Duration::from_millis(n);
    let mut reload = Reload::default();
    assert!(!reload.start(ms(0)));
    reload.event(ms(0));
    reload.event(ms(50));
    reload.event(ms(150));
    assert_eq!(reload.deadline(), Some(ms(200)));
    assert!(!reload.start(ms(199)));
    assert!(reload.start(ms(200)));
    assert!(!reload.start(ms(500)));
    // Saves during the load: one more load after it, none during it.
    reload.event(ms(300));
    reload.event(ms(350));
    assert_eq!(reload.deadline(), None);
    reload.done(ms(400));
    assert_eq!(reload.deadline(), Some(ms(600)));
    assert!(reload.start(ms(600)));
    reload.done(ms(700));
    assert_eq!(reload.deadline(), None);
}

#[test]
fn a_staged_run_follows_the_staging_dir_and_falls_back_to_the_live_files() {
    let root = tempfile::tempdir().unwrap();
    let live = vec![root.path().join("dashboard.toml")];
    let staged = Staged {
        dir: root.path().join(".staging"),
        files: vec![root.path().join(".staging/dashboard.toml")],
    };
    assert_eq!(layers(&live, None), live.as_slice());
    assert_eq!(layers(&live, Some(&staged)), live.as_slice());
    std::fs::create_dir(&staged.dir).unwrap();
    assert_eq!(layers(&live, Some(&staged)), staged.files.as_slice());
    std::fs::remove_dir(&staged.dir).unwrap();
    assert_eq!(layers(&live, Some(&staged)), live.as_slice());
}

#[test]
fn the_source_cache_skips_unchanged_data_for_a_while() {
    let cache = SourceCache::new(std::env::temp_dir());
    let t0 = Instant::now();
    assert!(cache.due("a", 1, t0));
    assert!(!cache.due("a", 1, t0 + Duration::from_secs(29)));
    assert!(cache.due("b", 1, t0));
    assert!(cache.due("a", 2, t0 + Duration::from_secs(29)));
    assert!(!cache.due("a", 2, t0 + Duration::from_secs(58)));
    assert!(cache.due("a", 2, t0 + Duration::from_secs(59)));
}

struct CountingHost(Mutex<HashMap<String, usize>>);

impl Host for CountingHost {
    fn builtin(&self, id: &str) -> Result<SourceData, String> {
        *self.0.lock().unwrap().entry(id.to_owned()).or_default() += 1;
        Ok(SourceData::default())
    }
    fn every(&self, _: &str) -> Duration {
        Duration::from_secs(60)
    }
    fn request(&self, _: &Request) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn source_env(&self) -> Vec<(String, String)> {
        Vec::new()
    }
    fn cwd(&self, _: &str) -> PathBuf {
        std::env::temp_dir()
    }
    fn look(&self) -> (Look, Option<String>) {
        (Look::default(), None)
    }
    fn plugins(&self) -> Vec<String> {
        Vec::new()
    }
    fn watch(&self, _: Box<dyn Fn(String) + Send + Sync>) {}
    fn get_newer_install(&self) -> Option<String> {
        None
    }
}

#[test]
fn renders_share_one_fetch_per_source() {
    let def = Definitions::layers(&[])
        .and_then(|layers| Definitions::load(&layers))
        .unwrap();
    let host = CountingHost(Mutex::default());
    let sizes = [(80, 24), (130, 24), (200, 24)];
    let ids = text_sources(def.clone(), "master", "demo", &host, &sizes);
    assert!(!ids.is_empty());
    let fetched = fetch(&def, &ids, &host);
    for (width, height) in sizes {
        render_fetched(
            def.clone(),
            "master",
            "demo",
            &host,
            &fetched,
            width,
            height,
        );
    }
    let counts = host.0.lock().unwrap();
    assert_eq!(counts.len(), ids.len());
    assert!(counts.values().all(|&n| n == 1));
}
