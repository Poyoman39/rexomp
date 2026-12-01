use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use rexomp_domain::ops::{ClientInfo, ClientKind};
use rexomp_domain::state::WorkerStatus;
use rexomp_memory::Kit;
use tempfile::TempDir;

use super::{EclipsImport, ImportReport, Outcome};
use crate::apply::Applier;
use crate::clock::FixedClock;
use crate::intents::Intents;
use crate::overlay::Overlay;
use crate::paths::StateDir;

const CLOCK: FixedClock = FixedClock(1_764_547_200_000);

fn client() -> ClientInfo {
    ClientInfo {
        kind: ClientKind::Cli,
        pid: 1,
        role: None,
        block: None,
    }
}

/// A synthetic eclips project state dir with the shapes eclips writes.
fn eclips(root: &Path) -> PathBuf {
    let source = root.join("eclips").join("demo");
    for dir in ["sessions", "briefs", "workers", "inbox/done", "views"] {
        fs::create_dir_all(source.join(dir)).unwrap();
    }
    fs::write(
        source.join("sessions/fix-login.md"),
        "**Goal.** Fix the login.\n\n**Done.** Fixed.\n\nomp session: s-1\n",
    )
    .unwrap();
    fs::write(
        source.join("sessions/add-export.md"),
        "**Goal.** Export.\n\nomp session: s-2\n",
    )
    .unwrap();
    fs::write(
        source.join("briefs/add-export.md"),
        "# Brief\n\nAdd a CSV export.\n",
    )
    .unwrap();
    fs::write(
        source.join("memory.md"),
        "# Memory\n\n- The API uses REST.\n",
    )
    .unwrap();
    let master = r#"{"rex_session": "session:1", "block": "block:m", "root": "/p/demo",
        "omp_session_id": "m-1", "omp_session_file": "/sessions/master.jsonl", "dashboard": "block:d"}"#;
    fs::write(source.join("master.json"), master).unwrap();
    fs::write(
        source.join("workers/add-export.session"),
        "/sessions/add-export.jsonl\n",
    )
    .unwrap();
    let workers = serde_json::json!([
        {
            "slug": "fix-login", "type": "Fix", "title": "Fix the login", "branch": "fix/login",
            "base": "origin/main", "worktree": "/p/demo-fix-login", "rex_session": "session:1",
            "block": "block:1", "window": "window:1", "status": "wrapped", "result": "success",
            "created_at": "2026-11-27T11:50:06Z", "wrapped_at": "2026-11-27T15:39:26Z"
        },
        {
            "slug": "add-export", "type": "Feat", "title": "Add an export", "branch": "feat/export",
            "base": "origin/main", "worktree": "/p/demo-add-export", "status": "active",
            "created_at": "2026-11-30T16:19:00Z"
        },
        { "slug": "broken", "status": "active" }
    ]);
    fs::write(source.join("workers.json"), workers.to_string()).unwrap();
    source
}

fn setup() -> (TempDir, StateDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let source = eclips(tmp.path());
    let dir = StateDir::new(tmp.path().join("state"));
    (tmp, dir, source)
}

fn run(dir: &StateDir, source: &Path, dry_run: bool) -> ImportReport {
    EclipsImport::run(dir, source, &Kit, &CLOCK, &client(), dry_run).unwrap()
}

fn outcome<'a>(report: &'a ImportReport, target: &str) -> &'a Outcome {
    &report
        .items
        .iter()
        .find(|item| item.target == target)
        .unwrap()
        .outcome
}

/// Every file under `root` with its content, permissions and mtime.
fn snapshot(root: &Path) -> Vec<(PathBuf, Vec<u8>, u32, std::time::SystemTime)> {
    let mut files = Vec::new();
    let mut dirs = vec![root.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let meta = entry.metadata().unwrap();
            if meta.is_dir() {
                dirs.push(entry.path());
            }
            let content = if meta.is_file() {
                fs::read(entry.path()).unwrap()
            } else {
                Vec::new()
            };
            files.push((
                entry.path(),
                content,
                meta.permissions().mode(),
                meta.modified().unwrap(),
            ));
        }
    }
    files.sort();
    files
}

fn set_read_only(root: &Path, read_only: bool) {
    for (path, _, mode, _) in snapshot(root) {
        let mode = if read_only {
            mode & !0o222
        } else {
            mode | 0o200
        };
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
}

#[test]
fn an_eclips_state_dir_becomes_memory_registry_done_log_and_a_proposal() {
    let (_tmp, dir, source) = setup();
    let report = run(&dir, &source, false);
    assert_eq!(outcome(&report, "summaries/fix-login.md"), &Outcome::Queued);
    assert_eq!(outcome(&report, "briefs/add-export.md"), &Outcome::Queued);
    assert_eq!(
        outcome(&report, "knowledge/eclips-memory.md"),
        &Outcome::Queued
    );
    assert_eq!(outcome(&report, "work/done/2026-W48.md"), &Outcome::Queued);
    assert!(matches!(
        outcome(&report, "worker broken"),
        Outcome::Skipped(_)
    ));
    assert!(
        report
            .proposal
            .unwrap()
            .starts_with("split knowledge/eclips-memory.md")
    );

    Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    let state = Overlay::read(&dir, &Kit).unwrap().state;
    assert_eq!(
        state.memory["summaries/fix-login.md"],
        fs::read_to_string(source.join("sessions/fix-login.md")).unwrap()
    );
    assert_eq!(
        state.memory["knowledge/eclips-memory.md"],
        "# Memory\n\n- The API uses REST.\n"
    );
    let active = state
        .workers
        .iter()
        .find(|w| w.slug == "add-export")
        .unwrap();
    assert_eq!(active.status, WorkerStatus::Active);
    assert_eq!(
        active.omp_session_file.as_deref(),
        Some("/sessions/add-export.jsonl")
    );
    let wrapped = state
        .workers
        .iter()
        .find(|w| w.slug == "fix-login")
        .unwrap();
    assert_eq!(wrapped.status, WorkerStatus::Wrapped);
    assert_eq!(
        state.done["2026-W48"]["fix-login"],
        "fix-login · [Fix] Fix the login · success"
    );
    assert_eq!(
        state.masters[0].omp_session_file.as_deref(),
        Some("/sessions/master.jsonl")
    );
    assert_eq!(fs::read_dir(dir.inbox_new()).unwrap().count(), 1);
}

#[test]
fn a_second_import_queues_nothing_pending_or_applied() {
    let (_tmp, dir, source) = setup();
    let first = run(&dir, &source, false);
    let queued = Intents::list(&dir).unwrap().len();
    let again = run(&dir, &source, false);
    assert!(
        again
            .items
            .iter()
            .all(|item| item.outcome != Outcome::Queued)
    );
    assert_eq!(Intents::list(&dir).unwrap().len(), queued);
    assert!(again.proposal.is_none());

    Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    let applied = run(&dir, &source, false);
    assert!(Intents::list(&dir).unwrap().is_empty());
    for (before, after) in first.items.iter().zip(&applied.items) {
        if before.outcome == Outcome::Queued {
            assert_eq!(after.outcome, Outcome::Present, "{}", after.target);
        }
    }
    assert_eq!(fs::read_dir(dir.inbox_new()).unwrap().count(), 1);
}

#[test]
fn a_dry_run_writes_nothing_and_eclips_is_never_modified() {
    let (_tmp, dir, source) = setup();
    set_read_only(&source, true);
    let before = snapshot(&source);

    let plan = run(&dir, &source, true);
    assert!(
        plan.items
            .iter()
            .any(|item| item.outcome == Outcome::Planned)
    );
    assert!(!dir.path().exists());

    run(&dir, &source, false);
    Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    assert_eq!(snapshot(&source), before);
    set_read_only(&source, false);
}

#[test]
fn existing_different_content_is_skipped_not_overwritten() {
    let (_tmp, dir, source) = setup();
    fs::create_dir_all(dir.memory().join("summaries")).unwrap();
    fs::write(dir.memory().join("summaries/fix-login.md"), "mine\n").unwrap();
    let report = run(&dir, &source, false);
    assert!(matches!(
        outcome(&report, "summaries/fix-login.md"),
        Outcome::Skipped(_)
    ));
    Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    assert_eq!(
        Overlay::read(&dir, &Kit).unwrap().state.memory["summaries/fix-login.md"],
        "mine\n"
    );
}

#[test]
fn the_launch_hook_imports_once() {
    let (_tmp, dir, source) = setup();
    let first = EclipsImport::first_launch(&dir, &source, &Kit, &CLOCK, &client()).unwrap();
    assert!(first.is_some());
    let second = EclipsImport::first_launch(&dir, &source, &Kit, &CLOCK, &client()).unwrap();
    assert!(second.is_none());
    let missing = dir.path().join("no-eclips");
    let other = StateDir::new(dir.path().join("other"));
    assert!(
        EclipsImport::first_launch(&other, &missing, &Kit, &CLOCK, &client())
            .unwrap()
            .is_none()
    );
}

#[test]
fn the_user_settings_become_a_toml_snippet() {
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().join("config");
    fs::write(
        &config,
        "# eclips user settings\nuser_name=Ada\nlanguage=French\nother=1\n",
    )
    .unwrap();
    assert_eq!(
        EclipsImport::config_snippet(&config).as_deref(),
        Some("[user]\nname = \"Ada\"\nlanguage = \"French\"\n")
    );
    assert_eq!(EclipsImport::config_snippet(&tmp.path().join("none")), None);
}
