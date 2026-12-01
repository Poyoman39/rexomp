use rexomp_domain::ops::{ClientInfo, ClientKind};
use rexomp_memory::Kit;
use rexomp_store::apply::Applier;
use rexomp_store::clock::FixedClock;
use rexomp_store::intents::Intents;
use rexomp_store::paths::StateDir;
use tempfile::TempDir;

use super::{MemoryClient, MemoryError, PutOutcome};

const CLOCK: FixedClock = FixedClock(1_764_547_200_000);
const PATH: &str = "decisions/tech/store.md";
const V1: &str = "# Store\n\nDecided: queue-only writes.\n\nWhy: P1.\n\nScope: state.\n";

fn state_dir() -> (TempDir, StateDir) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = StateDir::new(tmp.path().join("state"));
    (tmp, dir)
}

fn client() -> ClientInfo {
    ClientInfo {
        kind: ClientKind::Cli,
        pid: 1,
        role: Some("master".to_owned()),
        block: None,
    }
}

fn put(dir: &StateDir, base: &str, content: &str) -> PutOutcome {
    MemoryClient::put(dir, &CLOCK, client(), PATH, base, content).unwrap()
}

fn apply(dir: &StateDir) {
    Applier::open(dir, &CLOCK, &Kit).unwrap().drain().unwrap();
}

#[test]
fn a_stale_base_merges_cleanly_or_refuses_with_markers_and_the_core_agrees() {
    let (_tmp, dir) = state_dir();
    let PutOutcome::Queued {
        rev: r1,
        merged: false,
        ..
    } = put(&dir, MemoryClient::NONE, V1)
    else {
        panic!("first put");
    };
    // The core is down: reads see the pending write.
    assert_eq!(
        MemoryClient::get(&dir, PATH, None).unwrap(),
        (r1.clone(), V1.to_owned())
    );

    let m1 = V1.replace("Why: P1.", "Why: P1, never block.");
    let PutOutcome::Queued { rev: r2, .. } = put(&dir, &r1, &m1) else {
        panic!("second put");
    };
    // Another master still holds r1 and edits another line: merged with the change above.
    let m2 = V1.replace("Scope: state.", "Scope: state and memory.");
    let PutOutcome::Queued {
        merged: true,
        rev: r3,
        ..
    } = put(&dir, &r1, &m2)
    else {
        panic!("merge");
    };
    let merged = V1
        .replace("Why: P1.", "Why: P1, never block.")
        .replace("Scope: state.", "Scope: state and memory.");
    assert_eq!(MemoryClient::get(&dir, PATH, None).unwrap().1, merged);

    // A third edit of the same line from r1 conflicts: refused, nothing queued.
    let pending = Intents::list(&dir).unwrap().len();
    let m3 = V1.replace("Why: P1.", "Why: speed.");
    let PutOutcome::Conflict { markers, current } = put(&dir, &r1, &m3) else {
        panic!("conflict");
    };
    assert_eq!(current, r3);
    assert!(markers.contains("<<<<<<<") && markers.contains("Why: speed."));
    assert_eq!(Intents::list(&dir).unwrap().len(), pending);

    apply(&dir);
    assert_eq!(
        MemoryClient::get(&dir, PATH, None).unwrap(),
        (r3.clone(), merged)
    );
    // Older revs stay reachable for later merges and for `get --rev`.
    assert_eq!(MemoryClient::get(&dir, PATH, Some(&r2)).unwrap().1, m1);
    let log = MemoryClient::log(&dir, PATH).unwrap();
    let revs: Vec<&str> = log.iter().map(|entry| entry.rev.as_str()).collect();
    assert_eq!(revs, [r3.as_str(), r2.as_str(), r1.as_str()]);
}

#[test]
fn format_errors_refuse_and_budgets_only_warn() {
    let (_tmp, dir) = state_dir();
    let error = MemoryClient::put(&dir, &CLOCK, client(), PATH, "none", "no title\n").unwrap_err();
    assert!(matches!(error, MemoryError::Invalid(_)));
    let error =
        MemoryClient::put(&dir, &CLOCK, client(), "README.md", "none", "# x\n").unwrap_err();
    assert!(error.to_string().contains("generated"));

    let long = format!("# Big\n\nDecided: yes.\n\n{}\n", "x".repeat(1600));
    let PutOutcome::Queued { warnings, .. } = put(&dir, "none", &long) else {
        panic!("over budget still queues");
    };
    assert_eq!(warnings.len(), 1);
}

#[test]
fn rm_needs_the_current_rev_and_mv_an_empty_target() {
    let (_tmp, dir) = state_dir();
    let PutOutcome::Queued { rev, .. } = put(&dir, "none", V1) else {
        panic!("put");
    };
    let stale = MemoryClient::rm(&dir, &CLOCK, client(), PATH, "deadbeef").unwrap_err();
    assert!(matches!(stale, MemoryError::Stale { .. }));

    let to = "decisions/tech/queue.md";
    MemoryClient::mv(&dir, &CLOCK, client(), PATH, to).unwrap();
    assert!(MemoryClient::mv(&dir, &CLOCK, client(), PATH, to).is_err());
    MemoryClient::rm(&dir, &CLOCK, client(), to, &rev).unwrap();
    apply(&dir);
    assert!(
        MemoryClient::ls(&dir)
            .unwrap()
            .iter()
            .all(|entry| entry.generated)
    );
}

#[test]
fn the_index_is_served_from_the_overlay() {
    let (_tmp, dir) = state_dir();
    put(&dir, "none", V1);
    let (_, index) = MemoryClient::get(&dir, "README.md", None).unwrap();
    assert!(index.contains("[decisions/tech/store.md](decisions/tech/store.md): Decided:"));
    let listed = MemoryClient::ls(&dir).unwrap();
    let store = listed.iter().find(|entry| entry.path == PATH).unwrap();
    assert!(store.pending && !store.generated);
    apply(&dir);
    let listed = MemoryClient::ls(&dir).unwrap();
    assert!(!listed.iter().any(|entry| entry.pending));
}
