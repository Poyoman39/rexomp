use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use super::{add_attention_with, build_attention_prompt};
use crate::cli::review_hunks::parse_diff;

const DIFF: &str = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,3 +1,3 @@ fn main
 one
-two
+deux
 three
";

const ANSWER: &str = "{\"attention\":[{\"file\":1,\"hunk\":0,\"score\":0.8},{\"file\":2,\"hunk\":0,\"score\":0.9}],\"steps\":[{\"step\":\"core\",\"why\":\"Renames two.\",\"files\":[1,2]}]}";

fn add_counted(load: Value, cache: &std::path::Path, calls: &AtomicUsize) -> Value {
    add_attention_with(load, cache, None, &|_: &str| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(ANSWER.to_owned())
    })
}

#[test]
fn the_prompt_lists_each_hunk_with_numbered_signed_lines() {
    let prompt = build_attention_prompt(&parse_diff(DIFF), None);
    let hunks = prompt
        .split_once("flagged lines show whatever the hunk score.\n")
        .map(|(_, hunks)| hunks);
    assert_eq!(
        hunks,
        Some(
            "files:\n1. src/a.rs\n\nfile: 1\nhunk: 0\n@@ -1,3 +1,3 @@ fn main\n   1  one\n   2 -two\n   2 +deux\n   3  three\n"
        )
    );
}

#[test]
fn a_scored_diff_is_cached_by_its_text() {
    let dir = tempfile::tempdir().unwrap();
    let calls = AtomicUsize::new(0);
    add_counted(json!({ "diff": DIFF }), dir.path(), &calls);
    add_counted(json!({ "diff": DIFF }), dir.path(), &calls);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    add_counted(
        json!({ "diff": DIFF.replace("deux", "two!") }),
        dir.path(),
        &calls,
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn identical_diffs_in_one_load_are_scored_once() {
    let dir = tempfile::tempdir().unwrap();
    let calls = AtomicUsize::new(0);
    let load = add_counted(
        json!({ "diffs": [{ "name": "PR", "diff": DIFF }, { "name": "Both", "diff": DIFF }] }),
        dir.path(),
        &calls,
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(load["diffs"][0]["attention"], load["diffs"][1]["attention"]);
    assert_eq!(load["diffs"][1]["attention"][0]["score"], 0.8);
}

#[test]
fn only_diffs_with_hunks_get_attention_and_steps() {
    let dir = tempfile::tempdir().unwrap();
    let calls = AtomicUsize::new(0);
    let named = add_counted(
        json!({ "diffs": [{ "name": "Local", "diff": DIFF }, { "name": "Base", "diff": "" }] }),
        dir.path(),
        &calls,
    );
    assert_eq!(
        named["diffs"][0]["attention"],
        json!([{ "path": "src/a.rs", "hunk": 0, "score": 0.8 }])
    );
    assert_eq!(
        named["diffs"][0]["steps"],
        json!([{ "step": "core", "why": "Renames two.", "files": ["src/a.rs"] }])
    );
    assert_eq!(named["diffs"][1].get("attention"), None);
    assert_eq!(named["diffs"][1].get("steps"), None);
    let single = add_counted(json!({ "diff": DIFF }), dir.path(), &calls);
    assert_eq!(single["attention"][0]["hunk"], 0);
    assert_eq!(single["steps"][0]["files"], json!(["src/a.rs"]));
}

#[test]
fn a_failed_run_adds_nothing_and_is_not_cached() {
    let dir = tempfile::tempdir().unwrap();
    let failed = add_attention_with(json!({ "diff": DIFF }), dir.path(), None, &|_: &str| {
        Err("boom".to_owned())
    });
    assert_eq!(failed, json!({ "diff": DIFF }));
    let calls = AtomicUsize::new(0);
    add_counted(json!({ "diff": DIFF }), dir.path(), &calls);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}
