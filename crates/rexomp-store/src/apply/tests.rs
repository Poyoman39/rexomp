use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use rexomp_domain::ids::OpId;
use rexomp_domain::ops::{ClientInfo, ClientKind, Intent, Op};
use rexomp_domain::state::{Doc, Master, RexompTab, RexompTabStatus};
use rexomp_domain::wrap::{WrapResult, WrapStep};
use tempfile::TempDir;

use super::{Applier, Drained};
use rexomp_memory::Kit;

use crate::atomic::Atomic;
use crate::clock::FixedClock;
use crate::files::StateFiles;
use crate::intents::Intents;
use crate::journal::Journal;
use crate::overlay::Overlay;
use crate::paths::StateDir;
use crate::status::CoreStatus;

const CLOCK: FixedClock = FixedClock(1_000_000);

fn state_dir() -> (TempDir, StateDir) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = StateDir::new(tmp.path().join("state"));
    dir.create().unwrap();
    (tmp, dir)
}

fn intent(n: u64, op: Op) -> Intent {
    Intent {
        id: OpId::next(n, 0, None),
        at: n,
        client: ClientInfo {
            kind: ClientKind::Cli,
            pid: 7,
            role: None,
            block: None,
        },
        op,
    }
}

fn link(dir: &StateDir, intent: &Intent) {
    let path = dir.intents().join(format!("{}.json", intent.id));
    Atomic::create_new(&dir.tmp(), &path, &serde_json::to_vec(intent).unwrap()).unwrap();
}

fn note(key: &str, text: &str) -> Op {
    Op::DebugNoteSet {
        key: key.to_owned(),
        text: text.to_owned(),
    }
}

fn rexomp_tab() -> Box<RexompTab> {
    Box::new(RexompTab {
        slug: "s".to_owned(),
        kind: "feat".to_owned(),
        title: "S".to_owned(),
        branch: "s".to_owned(),
        base: "main".to_owned(),
        worktree: "/wt/s".to_owned(),
        location_policy: "sibling".to_owned(),
        rex_session: None,
        block: None,
        window: None,
        tab: None,
        status: RexompTabStatus::Active,
        model: None,
        prepared: false,
        links: Vec::new(),
        omp_session_file: None,
        created_at: 1,
        wrapped_at: None,
        result: None,
        spawned_by: None,
        wrap: None,
        branch_preexisting: false,
        parent: None,
        pr: None,
    })
}

/// Changed, unchanged and rejected ops over several files.
fn script() -> Vec<Intent> {
    let ops = vec![
        note("a", "1"),
        note("a", "1"),
        Op::DebugNoteRemoved {
            key: "missing".to_owned(),
        },
        Op::RexompTabSpawned {
            rexomp_tab: rexomp_tab(),
        },
        Op::RexompTabRexTab {
            slug: "s".to_owned(),
            rex_session: "r".to_owned(),
            block: "b".to_owned(),
            window: "w".to_owned(),
            tab: "t".to_owned(),
        },
        Op::MasterStarted {
            master: Master {
                id: "m".to_owned(),
                block: "mb".to_owned(),
                rex_session: "r".to_owned(),
                window: "w".to_owned(),
                pid: Some(1),
                omp_session_file: None,
                started_at: 1,
                last_active_at: 1,
                dashboard_block: None,
            },
        },
        Op::DebugNoteRemoved {
            key: "a".to_owned(),
        },
        note("b", "2"),
    ];
    ops.into_iter()
        .enumerate()
        .map(|(n, op)| intent(n as u64 + 1, op))
        .collect()
}

/// Everything durable a run leaves: file bytes, rejections, pending intents, journal ids, and
/// every file of the memory tree and the inbox.
#[derive(PartialEq, Eq, Debug)]
struct Disk {
    files: Vec<Option<String>>,
    rejected: Vec<(OpId, String)>,
    pending: usize,
    journal: Vec<(u64, OpId)>,
    tree: Vec<(String, String)>,
}

fn tree(root: &Path, prefix: &str, out: &mut Vec<(String, String)>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries {
        let entry = entry.unwrap();
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if entry.file_type().unwrap().is_dir() {
            tree(&entry.path(), &format!("{name}/"), out);
        } else {
            out.push((name, fs::read_to_string(entry.path()).unwrap()));
        }
    }
}

fn disk(dir: &StateDir) -> Disk {
    let mut journal = Vec::new();
    for path in [dir.journal_rotated(), dir.journal()] {
        let read = Journal::read(&path).unwrap();
        journal.extend(read.entries.iter().map(|e| (e.seq, e.intent.id)));
    }
    let mut files = Vec::new();
    tree(&dir.memory(), "memory/", &mut files);
    tree(&dir.inbox_new(), "inbox/", &mut files);
    files.sort();
    Disk {
        files: Doc::ALL
            .iter()
            .map(|doc| fs::read_to_string(dir.doc(*doc)).ok())
            .collect(),
        rejected: Intents::rejected(dir)
            .unwrap()
            .into_iter()
            .map(|(id, record)| (id, record.reason))
            .collect(),
        pending: Intents::list(dir).unwrap().len(),
        journal,
        tree: files,
    }
}

fn run(script: &[Intent]) -> (Drained, Disk) {
    let (_tmp, dir) = state_dir();
    script.iter().for_each(|intent| link(&dir, intent));
    let drained = Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    (drained, disk(&dir))
}

fn reference() -> Disk {
    let (drained, disk) = run(&script());
    assert_eq!(
        (drained.changed, drained.unchanged, drained.rejected),
        (6, 1, 1)
    );
    disk
}

/// Crashes at every checkpoint in turn, recovers, and compares with an uninterrupted run.
fn crash_everywhere(script: &[Intent], expected: &Disk) -> usize {
    let mut crashes = 0;
    for crash_at in 0.. {
        let (_tmp, dir) = state_dir();
        script.iter().for_each(|intent| link(&dir, intent));
        let mut applier = Applier::open(&dir, &CLOCK, &Kit).unwrap();
        applier.crash_at = Some(crash_at);
        if applier.drain().is_ok() {
            break;
        }
        drop(applier);
        crashes += 1;
        Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
        assert_eq!(&disk(&dir), expected, "crash at checkpoint {crash_at}");
    }
    crashes
}

#[test]
fn a_crash_at_any_step_then_replay_gives_the_same_state() {
    let expected = reference();
    assert_eq!(expected.journal.len(), 7);
    // Every intent passes at least two checkpoints.
    assert!(crash_everywhere(&script(), &expected) >= 16);
}

#[test]
fn two_crashes_in_a_row_still_converge() {
    let expected = reference();
    for first in 0..12 {
        let (_tmp, dir) = state_dir();
        script().iter().for_each(|intent| link(&dir, intent));
        for crash_at in [first, first / 2] {
            let mut applier = Applier::open(&dir, &CLOCK, &Kit).unwrap();
            applier.crash_at = Some(crash_at);
            let _ = applier.drain();
        }
        Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
        assert_eq!(
            disk(&dir),
            expected,
            "crashes at {first} then {}",
            first / 2
        );
    }
}

#[test]
fn a_torn_journal_line_is_dropped_and_its_intent_applied() {
    let expected = reference();
    let (_tmp, dir) = state_dir();
    let script = script();
    script[..3].iter().for_each(|intent| link(&dir, intent));
    Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    let mut journal = OpenOptions::new().append(true).open(dir.journal()).unwrap();
    journal.write_all(br#"{"seq":3,"id":"#).unwrap();
    script[3..].iter().for_each(|intent| link(&dir, intent));

    Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    assert_eq!(disk(&dir), expected);
}

#[test]
fn a_duplicate_intent_is_deleted_without_applying_it_again() {
    let (_tmp, dir) = state_dir();
    let first = intent(1, note("a", "1"));
    let second = intent(2, note("a", "2"));
    link(&dir, &first);
    link(&dir, &second);
    let mut applier = Applier::open(&dir, &CLOCK, &Kit).unwrap();
    applier.drain().unwrap();

    link(&dir, &first);
    let drained = applier.drain().unwrap();
    assert_eq!(drained.duplicates, 1);
    assert_eq!(applier.state().debug_notes["a"], "2");
    assert_eq!(disk(&dir).pending, 0);
}

#[test]
fn duplicates_are_still_caught_after_the_journal_rotates() {
    let (_tmp, dir) = state_dir();
    let intents: Vec<Intent> = (1..=3)
        .map(|n| intent(n, note("a", &n.to_string())))
        .collect();
    intents.iter().for_each(|intent| link(&dir, intent));
    let mut applier = Applier::open(&dir, &CLOCK, &Kit).unwrap();
    applier.set_rotate_at(1);
    applier.drain().unwrap();
    drop(applier);

    link(&dir, &intents[0]);
    let mut applier = Applier::open(&dir, &CLOCK, &Kit).unwrap();
    assert_eq!(applier.drain().unwrap().duplicates, 1);
    assert_eq!(applier.state().debug_notes["a"], "3");
    link(&dir, &intent(4, note("a", "4")));
    applier.drain().unwrap();
    let last = CoreStatus::read(&dir).unwrap().last_applied.unwrap();
    assert_eq!(last.seq, 4);
}

#[test]
fn a_late_intent_with_an_older_id_is_still_applied() {
    let (_tmp, dir) = state_dir();
    link(&dir, &intent(5, note("late", "no")));
    let mut applier = Applier::open(&dir, &CLOCK, &Kit).unwrap();
    applier.drain().unwrap();

    let late = intent(2, note("early", "yes"));
    link(&dir, &late);
    assert_eq!(applier.drain().unwrap().changed, 1);
    assert_eq!(applier.state().debug_notes["early"], "yes");
}

#[test]
fn a_rejected_intent_moves_to_rejected_with_its_reason() {
    let (_tmp, dir) = state_dir();
    let bad = intent(
        1,
        Op::DebugNoteRemoved {
            key: "nope".to_owned(),
        },
    );
    link(&dir, &bad);
    let drained = Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    assert_eq!(drained.rejected, 1);

    let rejected = Intents::rejected(&dir).unwrap();
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].0, bad.id);
    assert_eq!(rejected[0].1.reason, "no debug note nope");
    assert_eq!(rejected[0].1.intent["op"]["key"], "nope");
    assert!(Journal::read(&dir.journal()).unwrap().entries.is_empty());
    assert_eq!(disk(&dir).pending, 0);
}

#[test]
fn an_intent_from_a_newer_rexomp_blocks_the_ones_after_it() {
    let (_tmp, dir) = state_dir();
    let future = intent(1, note("a", "1"));
    let mut value = serde_json::to_value(&future).unwrap();
    value["op"]["type"] = "FromTheFuture".into();
    let path = dir.intents().join(format!("{}.json", future.id));
    fs::write(&path, value.to_string()).unwrap();
    link(&dir, &intent(2, note("b", "2")));

    let drained = Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    assert!(drained.blocked.unwrap().contains("newer rexomp"));
    assert_eq!(disk(&dir).pending, 2);
    assert_eq!(Overlay::read(&dir, &Kit).unwrap().unknown, 1);
}

#[test]
fn a_corrupt_intent_is_rejected() {
    let (_tmp, dir) = state_dir();
    let id = OpId::next(1, 0, None);
    fs::write(dir.intents().join(format!("{id}.json")), "{not json").unwrap();
    let drained = Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    assert_eq!(drained.rejected, 1);
    assert!(
        Intents::rejected(&dir).unwrap()[0]
            .1
            .reason
            .starts_with("unreadable intent")
    );
}

#[test]
fn a_newer_state_file_makes_the_core_read_only() {
    let (_tmp, dir) = state_dir();
    fs::write(
        dir.doc(Doc::Panes),
        r#"{"schema": 99, "seq": 1, "panes": []}"#,
    )
    .unwrap();
    link(&dir, &intent(1, note("a", "1")));
    let mut applier = Applier::open(&dir, &CLOCK, &Kit).unwrap();
    assert_eq!(applier.newer(), [Doc::Panes]);
    let drained = applier.drain().unwrap();
    assert_eq!(drained.changed, 0);
    assert!(drained.blocked.is_some());
    assert_eq!(disk(&dir).pending, 1);
}

#[test]
fn the_overlay_reads_its_own_writes_with_the_core_down() {
    let (_tmp, dir) = state_dir();
    let client = intent(0, note("x", "x")).client;
    Intents::append(&dir, &CLOCK, client.clone(), note("a", "1")).unwrap();
    Intents::append(&dir, &CLOCK, client, note("a", "2")).unwrap();

    let snapshot = Overlay::read(&dir, &Kit).unwrap();
    assert_eq!(snapshot.pending.len(), 2);
    assert_eq!(snapshot.state.debug_notes["a"], "2");
    assert!(snapshot.committed.debug_notes.is_empty());

    Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    let applied = Overlay::read(&dir, &Kit).unwrap();
    assert!(applied.pending.is_empty());
    assert_eq!(applied.state, snapshot.state);
    assert_eq!(applied.committed, snapshot.state);
}

#[test]
fn the_overlay_retries_when_the_core_commits_during_the_read() {
    let (_tmp, dir) = state_dir();
    link(&dir, &intent(1, note("a", "1")));
    let mut commits = 0;
    let snapshot = Overlay::read_with(&dir, &Kit, || {
        if commits == 0 {
            commits += 1;
            let drained: Drained = Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
            assert_eq!(drained.changed, 1);
        }
    })
    .unwrap();
    assert_eq!(snapshot.state.debug_notes["a"], "1");
    assert!(snapshot.pending.is_empty());
}

#[test]
fn appended_ids_sort_after_every_pending_intent_even_with_a_clock_behind() {
    let (_tmp, dir) = state_dir();
    let ahead = intent(CLOCK_MS + 60_000, note("a", "from a clock ahead"));
    link(&dir, &ahead);
    let appended = Intents::append(&dir, &CLOCK, ahead.client.clone(), note("a", "mine")).unwrap();
    assert!(appended.id > ahead.id);
    assert_eq!(
        Overlay::read(&dir, &Kit).unwrap().state.debug_notes["a"],
        "mine"
    );
}

const CLOCK_MS: u64 = 1_000_000;

#[test]
fn status_counts_pending_rejected_and_the_last_error() {
    let (_tmp, dir) = state_dir();
    link(&dir, &intent(1, note("a", "1")));
    link(
        &dir,
        &intent(
            2,
            Op::DebugNoteRemoved {
                key: "z".to_owned(),
            },
        ),
    );
    Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    link(&dir, &intent(3, note("b", "1")));
    fs::write(
        dir.core_log(),
        "t  INFO core: up\nt ERROR core: disk full\nt  WARN core: later\n",
    )
    .unwrap();

    let status = CoreStatus::read(&dir).unwrap();
    assert_eq!(status.pending, 1);
    assert_eq!(status.oldest_pending, Some(OpId::next(3, 0, None)));
    assert_eq!(status.rejected.len(), 1);
    assert_eq!(status.last_applied.unwrap().intent.op, note("a", "1"));
    assert_eq!(
        status.last_error.as_deref(),
        Some("t ERROR core: disk full")
    );
    assert_eq!(
        StateFiles::load(&dir, false).unwrap().seqs[Doc::DebugNotes.index()],
        1
    );
}

fn put(path: &str, base: Option<&str>, content: &str) -> Op {
    Op::MemoryPut {
        path: path.to_owned(),
        base: base.map(str::to_owned),
        content: content.to_owned(),
    }
}

const A1: &str = "# A\n\nDecided: one.\n\nline2\n\nline3\n";
const A2: &str = "# A\n\nDecided: one.\n\nline2 by m1\n\nline3\n";
const A3: &str = "# A\n\nDecided: one.\n\nline2\n\nline3 by m2\n";
const A4: &str = "# A\n\nDecided: one.\n\nline2 by m3\n\nline3\n";
const MERGED: &str = "# A\n\nDecided: one.\n\nline2 by m1\n\nline3 by m2\n";

/// Three masters write the same decision from the same base with the core down, then it moves.
fn memory_script() -> Vec<Intent> {
    let a = "decisions/tech/a.md";
    let ops = vec![
        put(a, None, A1),
        put(a, Some(A1), A2),
        put(a, Some(A1), A3),
        put(a, Some(A1), A4),
        Op::MemoryMoved {
            from: a.to_owned(),
            to: "decisions/tech/b.md".to_owned(),
        },
        put("knowledge/k.md", None, "# K\n\nObserved with rex 1: k.\n"),
        Op::MemoryRemoved {
            path: "knowledge/k.md".to_owned(),
            base: "# K\n\nObserved with rex 1: k.\n".to_owned(),
        },
        Op::DoneLogged {
            week: "2026-W49".to_owned(),
            slug: "s".to_owned(),
            line: "s: shipped the store".to_owned(),
        },
    ];
    ops.into_iter()
        .enumerate()
        .map(|(n, op)| intent(n as u64 + 1, op))
        .collect()
}

fn file<'a>(disk: &'a Disk, name: &str) -> Option<&'a str> {
    disk.tree
        .iter()
        .find(|(path, _)| path == name)
        .map(|(_, content)| content.as_str())
}

#[test]
fn concurrent_memory_writes_merge_and_a_losing_one_is_kept_aside() {
    let (drained, disk) = run(&memory_script());
    assert_eq!((drained.changed, drained.rejected), (7, 1));
    let mut changed = drained.memory.clone();
    changed.sort();
    assert_eq!(
        changed,
        [
            "decisions/tech/a.md",
            "decisions/tech/b.md",
            "knowledge/k.md"
        ]
    );
    assert_eq!(file(&disk, "memory/decisions/tech/b.md"), Some(MERGED));
    assert_eq!(file(&disk, "memory/decisions/tech/a.md"), None);
    assert_eq!(file(&disk, "memory/knowledge/k.md"), None);

    let losing = intent(4, Op::DebugNoteRemoved { key: String::new() }).id;
    let kept = format!("memory/.conflicts/decisions/tech/a.md.{losing}.md");
    assert_eq!(file(&disk, &kept), Some(A4));
    let message: serde_json::Value =
        serde_json::from_str(file(&disk, &format!("inbox/{losing}.json")).unwrap()).unwrap();
    assert_eq!(message["kind"], "proposal");
    assert_eq!(message["ref"], kept.trim_start_matches("memory/"));
    assert!(disk.rejected[0].1.contains("merge conflicts"));

    let history: Vec<&str> = disk
        .tree
        .iter()
        .filter(|(path, _)| path.starts_with("memory/.history/decisions/tech/a.md/"))
        .map(|(_, content)| content.as_str())
        .collect();
    assert_eq!(history, [A1, A2, MERGED]);

    let index = file(&disk, "memory/README.md").unwrap();
    assert!(index.contains("[decisions/tech/b.md](decisions/tech/b.md): Decided: one."));
    assert!(index.contains("work/done/2026-W49.md"));
    assert!(!index.contains("knowledge/k.md"));
    assert_eq!(
        file(&disk, "memory/work/done/2026-W49.md"),
        Some("# Done 2026-W49\n\n- s: shipped the store\n")
    );
}

#[test]
fn a_crash_at_any_memory_step_then_replay_gives_the_same_tree() {
    // Create, merge, conflict and move: every memory step, in few intents to stay fast.
    let all = memory_script();
    let script = &all[..5];
    let (_, expected) = run(script);
    assert!(crash_everywhere(script, &expected) >= 10);
}

#[test]
fn the_overlay_merges_pending_writes_like_the_core() {
    let (_tmp, dir) = state_dir();
    let script = memory_script();
    script[..4].iter().for_each(|intent| link(&dir, intent));
    let pending = Overlay::read(&dir, &Kit).unwrap();
    assert_eq!(pending.state.memory["decisions/tech/a.md"], MERGED);
    assert!(pending.committed.memory.is_empty());

    Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    assert_eq!(Overlay::read(&dir, &Kit).unwrap().state, pending.state);
}

#[test]
fn history_keeps_the_last_fifty_versions() {
    let (_tmp, dir) = state_dir();
    let path = "knowledge/k.md";
    let mut base: Option<String> = None;
    for n in 0..=crate::memory::HISTORY_KEPT + 5 {
        let content = format!("# K\n\nversion {n}\n");
        let clock = FixedClock(1_000 + n as u64);
        let mut next = Applier::open(&dir, &clock, &Kit).unwrap();
        link(
            &dir,
            &intent(n as u64 + 1, put(path, base.as_deref(), &content)),
        );
        next.drain().unwrap();
        base = Some(content);
    }
    let versions = crate::memory::MemoryFiles::history(&dir, path).unwrap();
    assert_eq!(versions.len(), crate::memory::HISTORY_KEPT);
    let newest = fs::read_to_string(&versions.last().unwrap().file).unwrap();
    assert_eq!(
        newest,
        format!("# K\n\nversion {}\n", crate::memory::HISTORY_KEPT + 4)
    );
    let oldest = fs::read_to_string(&versions[0].file).unwrap();
    assert_eq!(oldest, "# K\n\nversion 5\n");
}

#[test]
fn a_1_4_state_dir_opens_with_its_rexomp_tabs() {
    let (_tmp, dir) = state_dir();
    let client = serde_json::json!({"kind": "ext", "pid": 7, "role": "worker"});
    let spawned = serde_json::json!({
        "slug": "s", "type": "Feat", "title": "S", "branch": "feat/s", "base": "main",
        "worktree": "/wt/s", "location_policy": "sibling", "status": "active", "created_at": 1,
    });
    fs::write(
        dir.path().join("workers.json"),
        serde_json::json!({"schema": 1, "seq": 1, "workers": [spawned]}).to_string(),
    )
    .unwrap();
    let journaled = serde_json::json!({
        "seq": 2, "changed": true, "id": OpId::next(2, 0, None), "at": 2, "client": client,
        "op": {"type": "WorkerTab", "slug": "s", "rex_session": "r", "block": "b", "window": "w", "tab": "t"},
    });
    fs::write(dir.journal(), format!("{journaled}\n")).unwrap();
    let pending = OpId::next(3, 0, None);
    fs::write(
        dir.intents().join(format!("{pending}.json")),
        serde_json::json!({
            "id": pending, "at": 3, "client": client,
            "op": {"type": "WorkerRenamed", "slug": "s", "kind": "Fix", "title": "Renamed"},
        })
        .to_string(),
    )
    .unwrap();
    let rejected = OpId::next(1, 0, None);
    fs::create_dir_all(dir.rejected()).unwrap();
    fs::write(
        dir.rejected().join(format!("{rejected}.json")),
        serde_json::json!({
            "reason": "x", "rejected_at": 1,
            "intent": {"id": rejected, "at": 1, "client": client, "op": {"type": "WorkerSpawned", "worker": spawned}},
        })
        .to_string(),
    )
    .unwrap();

    let mut applier = Applier::open(&dir, &CLOCK, &Kit).unwrap();
    let drained = applier.drain().unwrap();
    assert_eq!((drained.changed, drained.blocked), (1, None));
    let tab = &applier.state().rexomp_tabs[0];
    assert_eq!(
        (tab.tab.as_deref(), tab.title.as_str()),
        (Some("t"), "Renamed")
    );
    assert!(!dir.path().join("workers.json").exists());
    let loaded = StateFiles::load(&dir, false).unwrap();
    assert_eq!(loaded.state.rexomp_tabs, applier.state().rexomp_tabs);
    let journal = Journal::read(&dir.journal()).unwrap();
    assert_eq!(
        journal
            .entries
            .iter()
            .map(|entry| entry.intent.client.role.as_deref())
            .collect::<Vec<_>>(),
        [Some("rexomp_tab"); 2]
    );
    let (_, record) = &Intents::rejected(&dir).unwrap()[0];
    assert_eq!(record.intent["op"]["type"], "RexompTabSpawned");
    assert_eq!(record.intent["op"]["rexomp_tab"], spawned);
    assert_eq!(record.intent["client"]["role"], "rexomp_tab");
}

#[test]
fn a_rejected_op_leaves_the_state_and_the_state_files_untouched() {
    let (_tmp, dir) = state_dir();
    let a = "decisions/tech/a.md";
    let setup = [
        put(a, None, A1),
        put(a, Some(A1), A2),
        Op::RexompTabSpawned {
            rexomp_tab: rexomp_tab(),
        },
        note("a", "1"),
    ];
    let rejected = [
        put(a, Some(A1), A4),
        Op::MemoryRemoved {
            path: a.to_owned(),
            base: A1.to_owned(),
        },
        Op::MemoryMoved {
            from: "knowledge/missing.md".to_owned(),
            to: "knowledge/x.md".to_owned(),
        },
        Op::RexompTabRexTab {
            slug: "nope".to_owned(),
            rex_session: "r".to_owned(),
            block: "b".to_owned(),
            window: "w".to_owned(),
            tab: "t".to_owned(),
        },
        Op::WrapStepDone {
            slug: "s".to_owned(),
            step: WrapStep::Branch,
        },
        Op::DebugNoteRemoved {
            key: "missing".to_owned(),
        },
    ];
    let mut intents = setup
        .into_iter()
        .chain(rejected)
        .enumerate()
        .map(|(n, op)| intent(n as u64 + 1, op));
    intents
        .by_ref()
        .take(4)
        .for_each(|intent| link(&dir, &intent));
    let mut applier = Applier::open(&dir, &CLOCK, &Kit).unwrap();
    applier.drain().unwrap();
    let state = applier.state().clone();
    let before = disk(&dir);

    intents.for_each(|intent| link(&dir, &intent));
    let drained = applier.drain().unwrap();
    assert_eq!((drained.changed, drained.rejected), (0, 6));
    assert_eq!(applier.state(), &state);
    let after = disk(&dir);
    assert_eq!(after.files, before.files);
    assert_eq!(after.journal, before.journal);
    assert_eq!(Overlay::read(&dir, &Kit).unwrap().committed, state);
}

#[test]
fn pruning_wrapped_tabs_survives_a_crash_at_any_step() {
    let spawn = |slug: &str| Op::RexompTabSpawned {
        rexomp_tab: Box::new(RexompTab {
            slug: slug.to_owned(),
            branch: slug.to_owned(),
            ..*rexomp_tab()
        }),
    };
    let script: Vec<Intent> = [
        spawn("old"),
        Op::RexompTabWrapped {
            slug: "old".to_owned(),
            result: WrapResult::Success,
            at: 5,
        },
        spawn("live"),
        Op::RexompTabsPruned { wrapped_before: 10 },
    ]
    .into_iter()
    .enumerate()
    .map(|(n, op)| intent(n as u64 + 1, op))
    .collect();
    let (drained, expected) = run(&script);
    assert_eq!(drained.changed, 4);
    let tabs = expected.files[Doc::RexompTabs.index()].as_deref().unwrap();
    assert!(tabs.contains("\"live\"") && !tabs.contains("\"old\""));
    let in_flight = file(&expected, "memory/work/in-flight.md").unwrap();
    assert!(in_flight.contains("live") && !in_flight.contains("old"));
    assert!(crash_everywhere(&script, &expected) >= 8);
}

#[test]
fn only_the_newest_rejected_intents_are_kept() {
    let (_tmp, dir) = state_dir();
    let kept = super::REJECTED_KEPT;
    for n in 1..=kept as u64 + 2 {
        let missing = Op::DebugNoteRemoved { key: n.to_string() };
        link(&dir, &intent(n, missing));
    }
    let drained = Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();
    assert_eq!(drained.rejected, kept + 2);
    let ids: Vec<OpId> = Intents::rejected(&dir)
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(ids.len(), kept);
    assert_eq!(ids[0], OpId::next(3, 0, None));
}
