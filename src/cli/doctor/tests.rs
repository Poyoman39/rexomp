use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rexomp_config::{Loader, Sources};
use rexomp_domain::ids::OpId;
use rexomp_domain::update::Receipt;
use rexomp_exec::cmd::{Cmd, ExecError, Output, Runner};
use rexomp_plugin::catalog::{Catalog, Entry};
use rexomp_plugin::manifest::Manifest;
use rexomp_store::intents::RejectedIntent;
use rexomp_store::status::StatusReport;
use serde_json::json;

use super::*;
use crate::cli::core::{CoreProcessState, CoreSection};

/// Answers by program name; a missing name fails to spawn.
struct Fake(Mutex<Vec<(&'static str, Result<Output, ()>)>>);

impl Runner for Fake {
    fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
        let program = cmd.program().to_string_lossy().into_owned();
        let answers = self.0.lock().unwrap();
        match answers.iter().find(|(name, _)| *name == program) {
            Some((_, Ok(output))) => Ok(output.clone()),
            Some((_, Err(()))) => Err(ExecError::Timeout {
                cmd: cmd.to_string(),
                after: cmd.deadline(),
            }),
            None => Err(ExecError::Spawn {
                cmd: cmd.to_string(),
                source: std::io::Error::from(std::io::ErrorKind::NotFound),
            }),
        }
    }
}

fn out(stdout: &str) -> Result<Output, ()> {
    Ok(Output {
        code: 0,
        stdout: stdout.to_owned(),
        stderr: String::new(),
    })
}

fn update() -> Update {
    Doctor::update(Receipt::Ours, true, false, None)
}

fn report(
    versions: Versions,
    core: Option<CoreSection>,
    plugins: Vec<PluginRow>,
    config: ConfigSection,
    terminal: Terminal,
) -> Report {
    Report {
        healthy: true,
        problems: Vec::new(),
        versions,
        update: update(),
        core,
        plugins,
        log: Vec::new(),
        config,
        rex_trust: Some(Trust::On),
        terminal,
        paths: Paths::default(),
    }
    .with_problems()
}

fn versions() -> Versions {
    let found = |v: &str| Tool {
        version: Some(v.to_owned()),
        error: None,
    };
    Versions {
        rexomp: "1.0.0".to_owned(),
        omp: found("19.4.0"),
        rex: found("0.1.0"),
        dinoculus: found("0.1.0"),
    }
}

fn healthy() -> Report {
    report(
        versions(),
        None,
        Vec::new(),
        ConfigSection::default(),
        Terminal::Ok,
    )
}

#[test]
fn each_state_of_the_trust_rule_says_what_to_do_about_it() {
    let says = |trust: Option<Trust>| {
        let report = Report {
            rex_trust: trust,
            ..healthy()
        };
        let text = report.text();
        let line = text.lines().skip_while(|line| *line != "rex").nth(1);
        line.unwrap().to_owned()
    };
    assert!(says(Some(Trust::On)).contains("  reopens"));
    assert!(says(Some(Trust::Missing)).contains("rexomp rex-trust"));
    assert!(says(Some(Trust::Other("init.lua:3".to_owned()))).contains("init.lua:3"));
    assert!(says(None).contains("did not say"));
    // `rex-trust` would refuse in these.
    for (trust, advice) in [
        (Trust::Broken, "rex config check"),
        (Trust::Unsupported, "update it"),
    ] {
        let said = says(Some(trust));
        assert!(
            said.contains(advice) && !said.contains("rex-trust"),
            "{said}"
        );
    }
}

#[test]
fn a_missing_dinoculus_is_shown_but_never_a_problem() {
    let versions = Versions {
        dinoculus: Doctor::dinoculus(&Fake(Mutex::new(Vec::new()))),
        ..versions()
    };
    let report = report(
        versions,
        None,
        Vec::new(),
        ConfigSection::default(),
        Terminal::Ok,
    );
    assert!(report.healthy, "{:?}", report.problems);
    assert!(
        report
            .text()
            .contains("dinoculus   not installed (optional, for rexomp review)")
    );
}

#[test]
fn versions_parse_omp_and_rex_and_name_a_missing_or_hung_tool() {
    let fake = Fake(Mutex::new(vec![
        ("omp", out("omp/19.4.0\n")),
        ("rex", out("rex 0.1.0-preview.25\ncommit: abc\n")),
        ("dinoculus", out("dinoculus 0.2.0\n")),
    ]));
    assert_eq!(Doctor::dinoculus(&fake).version.as_deref(), Some("0.2.0"));
    assert_eq!(Doctor::omp(&fake).version.as_deref(), Some("19.4.0"));
    assert_eq!(
        Doctor::rex(&fake).version.as_deref(),
        Some("0.1.0-preview.25")
    );
    let hung = Fake(Mutex::new(vec![("omp", Err(()))]));
    assert!(Doctor::omp(&hung).error.unwrap().contains("did not finish"));
    let missing = Doctor::rex(&hung);
    assert_eq!(missing.version, None);
    let mut versions = versions();
    versions.rex = missing;
    let report = report(
        versions,
        None,
        Vec::new(),
        ConfigSection::default(),
        Terminal::Ok,
    );
    assert!(!report.healthy);
    assert!(
        report.problems[0].starts_with("rex: "),
        "{:?}",
        report.problems
    );
}

#[test]
fn update_says_install_kind_and_why_auto_update_is_off() {
    let ours = update();
    assert_eq!(
        (ours.install, ours.auto, ours.off_by),
        ("release", true, None)
    );
    let dev = Doctor::update(Receipt::Missing, true, false, Some("[t] up to date".into()));
    assert_eq!(dev.install, "dev");
    assert!(!dev.auto);
    assert_eq!(dev.last_check.as_deref(), Some("[t] up to date"));
    let brew = Doctor::update(Receipt::Homebrew, true, false, None);
    assert_eq!(
        (brew.install, brew.off_by),
        ("homebrew", Some("installed with Homebrew"))
    );
    assert_eq!(
        Doctor::update(Receipt::Ours, false, true, None).off_by,
        Some("update.auto = false")
    );
    assert_eq!(
        Doctor::update(Receipt::Ours, true, true, None).off_by,
        Some("REXOMP_NO_UPDATE")
    );
    let other = Doctor::update(
        Receipt::Other {
            prefix: "/opt".into(),
        },
        true,
        false,
        None,
    );
    let mut report = healthy();
    report.update = other;
    assert!(report.find_problems()[0].contains("/opt"));
}

fn status(pending: usize) -> StatusReport {
    let id = OpId::next(1_000, 7, None);
    StatusReport {
        leader_pid: None,
        pending,
        oldest_pending: (pending > 0).then_some(id),
        last_applied: None,
        rejected: vec![(
            id,
            RejectedIntent {
                reason: "slug taken".to_owned(),
                rejected_at: 1_000,
                intent: json!({ "op": { "type": "RexompTabSpawned" } }),
            },
        )],
        last_error: Some("boom".to_owned()),
    }
}

fn core(process: CoreProcessState, pending: usize) -> CoreSection {
    CoreSection::of(process, PathBuf::from("/state"), status(pending), 61_000)
}

#[test]
fn core_offline_with_pending_or_unresponsive_is_a_problem_history_is_not() {
    let running = CoreProcessState::Running {
        pid: 9,
        version: env!("CARGO_PKG_VERSION").into(),
        subscribers: 1,
        masters: 1,
    };
    let fine = core(running, 2);
    assert!(fine.problems().is_empty());
    let lines = fine.lines().join("\n");
    assert!(
        lines.contains(&format!("running (pid 9, v{}", env!("CARGO_PKG_VERSION"))),
        "{lines}"
    );
    assert!(lines.contains("pending     2, oldest 1m ago"), "{lines}");
    assert!(lines.contains("RexompTabSpawned: slug taken"), "{lines}");
    assert!(lines.contains("last error  boom"), "{lines}");
    assert!(!lines.contains("core offline"));
    assert!(core(CoreProcessState::Offline, 0).problems().is_empty());
    let outdated = core(
        CoreProcessState::Running {
            pid: 9,
            version: "0.0.1".into(),
            subscribers: 0,
            masters: 0,
        },
        0,
    );
    assert!(outdated.problems()[0].contains("runs v0.0.1"));
    let offline = core(CoreProcessState::Offline, 3);
    assert!(
        offline
            .lines()
            .join("\n")
            .contains("core offline · 3 pending")
    );
    assert!(offline.problems()[0].contains("3 pending"));
    let hung = core(CoreProcessState::Unresponsive { pid: 4 }, 0);
    assert!(hung.problems()[0].contains("pid 4"));
    let report = report(
        versions(),
        Some(hung),
        Vec::new(),
        ConfigSection::default(),
        Terminal::Ok,
    );
    assert!(!report.healthy);
}

fn manifest(name: &str, command: &str, dir: &Path) -> Manifest {
    let mut manifest = Manifest::parse(&format!(
            "name = \"{name}\"\nversion = \"0.1.0\"\napi = 1\ndescription = \"d\"\ncommand = [{command}]\n"
        ))
        .unwrap();
    manifest.dir = Some(dir.join(name));
    manifest
}

fn entry(name: &str, manifest: Result<Manifest, String>) -> Entry {
    Entry {
        name: name.to_owned(),
        builtin: false,
        manifest,
    }
}

#[test]
fn plugins_have_a_state_and_say_why_one_is_not_loaded() {
    let tmp = tempfile::tempdir().unwrap();
    let ok = |name: &str| manifest(name, "\"python3\", \"p.py\"", tmp.path());
    let mut catalog = Catalog {
        entries: vec![
            Entry {
                name: "scripts".into(),
                builtin: true,
                manifest: Ok(
                    Manifest::parse("name = \"scripts\"\nversion = \"1\"\napi = 1\n").unwrap(),
                ),
            },
            entry("good", Ok(ok("good"))),
            entry("lazy", Ok(ok("lazy"))),
            entry("gone", Ok(manifest("gone", "\"./nope\"", tmp.path()))),
            entry("flaky", Ok(ok("flaky"))),
            entry("dead", Ok(ok("dead"))),
            entry(
                "old",
                Err("old/plugin.toml: plugin API 2, this rexomp speaks 1".into()),
            ),
            entry("off", Err("off/plugin.toml: bad".into())),
        ],
    };
    catalog.entries.push(entry("refused", Ok(ok("refused"))));
    let enabled: Vec<String> = [
        "scripts", "good", "lazy", "gone", "flaky", "dead", "old", "refused", "ghost",
    ]
    .map(String::from)
    .to_vec();
    let core = json!({
        "good": { "running": true, "pid": 42, "crashes": 0, "broken": false },
        "flaky": { "running": false, "crashes": 2, "broken": false, "last_error": "exit 1" },
        "dead": { "running": false, "crashes": 5, "broken": true, "last_error": "exit 2" },
        "refused": { "problem": "cannot be created" },
    });
    let missing = |m: &Manifest| Doctor::missing_command(m, Some("/nowhere".as_ref()));
    let rows = Doctor::plugins(
        &catalog,
        &enabled,
        Some(&core),
        &|name| Some(format!("{name}: Traceback")),
        &|m| {
            // Only the `./nope` command is missing here; python3 is assumed found.
            (m.command[0] == "./nope").then(|| missing(m)).flatten()
        },
    );
    let by = |name: &str| rows.iter().find(|r| r.name == name).unwrap();
    assert_eq!(by("scripts").state, PluginState::Loaded);
    assert_eq!(
        (by("good").state, by("good").pid),
        (PluginState::Running, Some(42))
    );
    assert_eq!(by("lazy").state, PluginState::Stopped);
    assert_eq!(by("gone").state, PluginState::NotLoaded);
    assert!(
        by("gone")
            .reason
            .as_deref()
            .unwrap()
            .contains("`./nope` not found")
    );
    assert_eq!(by("flaky").state, PluginState::Crashed);
    assert_eq!(by("dead").state, PluginState::Broken);
    assert_eq!(by("dead").reason.as_deref(), Some("exit 2"));
    assert_eq!(by("dead").last_stderr.as_deref(), Some("dead: Traceback"));
    assert_eq!(by("old").state, PluginState::NotLoaded);
    assert!(
        by("old")
            .reason
            .as_deref()
            .unwrap()
            .contains("plugin API 2")
    );
    assert_eq!(by("refused").reason.as_deref(), Some("cannot be created"));
    assert_eq!(by("ghost").reason.as_deref(), Some("not installed"));
    assert_eq!(by("off").state, PluginState::Disabled);
    assert_eq!(rows.last().unwrap().name, "off");

    let report = report(
        versions(),
        None,
        rows,
        ConfigSection::default(),
        Terminal::Ok,
    );
    // gone, flaky, dead, old, refused, ghost; a disabled plugin's bad manifest is not one.
    assert_eq!(report.problems.len(), 6, "{:?}", report.problems);
    let text = report.text();
    assert!(
        text.contains("old             not loaded: old/plugin.toml: plugin API 2"),
        "{text}"
    );
    assert!(text.contains("last stderr: dead: Traceback"), "{text}");
}

#[test]
fn core_offline_leaves_external_plugins_stopped() {
    let tmp = tempfile::tempdir().unwrap();
    let catalog = Catalog {
        entries: vec![entry("p", Ok(manifest("p", "\"sh\"", tmp.path())))],
    };
    let rows = Doctor::plugins(&catalog, &["p".into()], None, &|_| None, &|_| None);
    assert_eq!(rows[0].state, PluginState::Stopped);
}

#[test]
fn missing_command_looks_in_the_plugin_dir_then_on_path() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("p");
    std::fs::create_dir_all(&dir).unwrap();
    let run = dir.join("run");
    std::fs::write(&run, "#!/bin/sh\n").unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("tool"), "").unwrap();
    std::fs::set_permissions(bin.join("tool"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = bin.as_os_str();
    let check =
        |command: &str| Doctor::missing_command(&manifest("p", command, tmp.path()), Some(path));
    assert!(check("\"./run\"").unwrap().contains("not executable"));
    std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(check("\"./run\""), None);
    assert_eq!(check("\"tool\""), None);
    assert!(check("\"nope\"").is_some());
}

#[test]
fn log_keeps_the_last_warn_and_error_lines_oldest_first() {
    let mut text = String::new();
    for i in 0..30 {
        text.push_str(&format!("2026-12-01T00:00:{i:02}Z  INFO core: tick {i}\n"));
        text.push_str(&format!("2026-12-01T00:00:{i:02}Z  WARN core: slow {i}\n"));
    }
    text.push_str("2026-12-01T00:01:00Z ERROR core: boom\n");
    let lines = Doctor::warnings(&text, 20);
    assert_eq!(lines.len(), 20);
    assert!(lines[0].ends_with("slow 11"));
    assert!(lines[19].ends_with("boom"));
    assert!(lines.iter().all(|l| !l.contains("INFO")));
}

#[test]
fn config_lists_files_and_invalid_values_with_their_line() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("rexomp");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), "\n[update]\nauto = \"yes\"\n").unwrap();
    let sources = Sources {
        config_home: tmp.path().to_owned(),
        home: None,
        project: None,
        env: Vec::new(),
    };
    let loaded = Loader::default().load(&sources, std::time::Duration::from_secs(5));
    let config = Doctor::config(&loaded);
    assert_eq!(config.files[0].state, "loaded");
    assert_eq!(config.diagnostics.len(), 1, "{:?}", config.diagnostics);
    assert!(
        config.diagnostics[0].contains("config.toml:3:"),
        "{:?}",
        config.diagnostics
    );
    let report = report(versions(), None, Vec::new(), config, Terminal::Ok);
    assert!(report.problems[0].starts_with("config "));
}

#[test]
fn raw_terminal_is_a_problem_and_the_reset_hint_is_always_shown() {
    let raw = report(
        versions(),
        None,
        Vec::new(),
        ConfigSection::default(),
        Terminal::Raw,
    );
    assert!(raw.problems[0].contains("--reset-tty"));
    assert!(healthy().text().contains("rexomp doctor --reset-tty"));
}

#[test]
fn healthy_only_without_problems_and_json_says_so() {
    let fine = healthy();
    assert!(fine.healthy);
    assert!(fine.text().ends_with("healthy\n"));
    let json = serde_json::to_value(&fine).unwrap();
    assert_eq!(json["healthy"], true);
    assert_eq!(json["versions"]["omp"]["version"], "19.4.0");
    let raw = report(
        versions(),
        None,
        Vec::new(),
        ConfigSection::default(),
        Terminal::Raw,
    );
    assert!(!raw.healthy);
    assert!(raw.text().contains("1 problem(s)"));
}
