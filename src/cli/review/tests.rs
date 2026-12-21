use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rexomp_domain::state::RexompTab;
use rexomp_exec::{Cmd, ExecError, Output, Runner};
use rexomp_gh::{GhCli, PrRef};
use rexomp_git::{GitCli, GitDeadlines};
use rexomp_store::paths::StateDir;
use serde_json::json;

use super::{
    NamedLoad, SelectedDiff, Submission, Target, WorktreeDiff, WorktreeReview, build_images,
    build_message, build_named_load, find_events, find_from, find_pr_head, is_image, parse_diff,
    submit_review, to_draft_threads, to_github_comments,
};

fn rexomp_tab(slug: &str, worktree: &str) -> RexompTab {
    serde_json::from_value(json!({
        "slug": slug, "type": "Fix", "title": "t", "branch": slug, "base": "origin/main",
        "worktree": worktree, "location_policy": "sibling", "status": "active", "created_at": 0,
    }))
    .unwrap()
}

#[test]
fn a_target_is_a_pr_url_then_a_slug_then_a_path() {
    let tabs = [rexomp_tab("fix-login", "/no/such/fix-login")];
    let pr = PrRef {
        owner: "o".to_owned(),
        name: "r".to_owned(),
        number: 21815,
    };
    assert_eq!(
        Target::parse("https://github.com/o/r/pull/21815/files?w=1#top", &tabs),
        Target::Pr(pr.clone())
    );
    assert_eq!(pr.url(), "https://github.com/o/r/pull/21815");
    assert_eq!(
        Target::parse("fix-login", &tabs),
        Target::Worktree(PathBuf::from("/no/such/fix-login"))
    );
    assert_eq!(
        Target::parse("/no/such/other", &tabs),
        Target::Worktree(PathBuf::from("/no/such/other"))
    );
    assert_eq!(
        Target::parse("https://github.com/o/r/issues/3", &tabs),
        Target::Worktree(PathBuf::from("https://github.com/o/r/issues/3"))
    );
}

fn submission() -> Submission {
    serde_json::from_value(json!({
        "event": "REQUEST_CHANGES",
        "body": "Nearly   there",
        "comments": [
            { "path": "src/a.rs", "line": 12, "side": "RIGHT", "quote": "    let  total =\tsum(values);  ", "body": "Rename\nthis   variable" },
            { "path": "src/b.rs", "line": 40, "side": "LEFT", "quote": "fn legacy() {}", "body": "Keep it" },
        ],
        "replies": [{ "thread": "PRRT_1", "body": "Fixed" }],
    }))
    .unwrap()
}

#[test]
fn agent_feedback_becomes_one_line_with_removed_lines_marked_and_replies_last() {
    assert_eq!(
        build_message(&submission()),
        "Review from dinoculus. Verdict: Request changes. General comment: Nearly there. \
         Apply these review comments: \
         src/a.rs:12 `let total = sum(values);` Rename this variable · \
         src/b.rs:40 (removed) `fn legacy() {}` Keep it · \
         reply on thread PRRT_1: Fixed"
    );
}

#[test]
fn pr_comments_become_one_review_with_a_variable_set_per_thread() {
    let submission = submission();
    let args = GhCli::review_args(
        "PR_kw1",
        "REQUEST_CHANGES",
        submission.body.as_deref(),
        &to_draft_threads(&submission.comments),
    );
    let fields: Vec<&str> = args.iter().skip(2).map(String::as_str).collect();
    assert_eq!(
        fields,
        [
            "-f",
            "pr=PR_kw1",
            "-f",
            "event=REQUEST_CHANGES",
            "-f",
            "body=Nearly   there",
            "-f",
            "path0=src/a.rs",
            "-F",
            "line0=12",
            "-f",
            "side0=RIGHT",
            "-f",
            "body0=Rename\nthis   variable",
            "-f",
            "path1=src/b.rs",
            "-F",
            "line1=40",
            "-f",
            "side1=LEFT",
            "-f",
            "body1=Keep it",
        ]
    );
    assert!(args[1].starts_with(
        "query=mutation($pr: ID!, $event: PullRequestReviewEvent!, $body: String, $path0: String!, $line0: Int!, $side0: DiffSide!, $body0: String!, $path1:"
    ));
    assert!(args[1].contains(
        "body: $body, threads: [{ path: $path0, line: $line0, side: $side0, body: $body0 }, { path: $path1, line: $line1, side: $side1, body: $body1 }]"
    ));
}

struct FakeGh {
    own: bool,
    seen: Mutex<Vec<String>>,
}

impl Runner for FakeGh {
    fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
        let line = cmd.to_string();
        let stdout = if line.contains("viewerDidAuthor") {
            json!(["PR_kw1", self.own]).to_string()
        } else {
            String::new()
        };
        self.seen.lock().unwrap().push(line);
        Ok(Output {
            code: 0,
            stdout,
            stderr: String::new(),
        })
    }
}

fn submit_approve(own: bool, body: Option<&str>) -> (Option<String>, Vec<String>) {
    let runner = Arc::new(FakeGh {
        own,
        seen: Mutex::new(Vec::new()),
    });
    let gh = GhCli::with_runner(runner.clone(), Duration::from_secs(5));
    let pr = PrRef {
        owner: "o".to_owned(),
        name: "r".to_owned(),
        number: 7,
    };
    let submission: Submission =
        serde_json::from_value(json!({ "event": "APPROVE", "body": body })).unwrap();
    let status = submit_review(&gh, Path::new("/repo"), &pr, &submission, &[])
        .ok()
        .unwrap();
    let seen = runner.seen.lock().unwrap().clone();
    (status, seen)
}

#[test]
fn a_bare_approve_reaches_github_but_my_own_pr_only_gets_a_comment_with_a_body() {
    let (status, seen) = submit_approve(false, None);
    assert_eq!(status.as_deref(), Some("review submitted on #7"));
    assert!(seen[1].contains("-f pr=PR_kw1 -f event=APPROVE"));
    let (status, seen) = submit_approve(true, None);
    assert_eq!((status, seen.len()), (None, 1));
    let (status, seen) = submit_approve(true, Some("Ship it"));
    assert_eq!(status.as_deref(), Some("review submitted on #7"));
    assert!(seen[1].contains("-f pr=PR_kw1 -f event=COMMENT -f body=Ship it"));
}

#[test]
fn my_own_pr_only_offers_a_comment() {
    assert_eq!(
        find_events(false),
        ["COMMENT", "APPROVE", "REQUEST_CHANGES"]
    );
    assert_eq!(find_events(true), ["COMMENT"]);
}

const LOCAL: &str = "\
--- a/src/a.rs
+++ b/src/a.rs
@@ -2,0 +3,2 @@
+local one
+local two
";

const BOTH: &str = "\
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,2 +1,5 @@
 m1
+pr a
+local one
+local two
 m2
@@ -20 +23 @@
-old twenty
+new twenty
";

const PR: &str = "\
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,0 +2 @@
+pr a
@@ -20 +21 @@
-old twenty
+new twenty
";

#[test]
fn github_gets_pr_and_mapped_both_comments_and_skips_the_rest() {
    let submission: Submission = serde_json::from_value(json!({
        "event": "COMMENT",
        "comments": [
            { "path": "src/a.rs", "line": 3, "side": "RIGHT", "quote": "", "body": "local", "diff": "Local" },
            { "path": "src/a.rs", "line": 21, "side": "RIGHT", "quote": "", "body": "pr", "diff": "PR" },
            { "path": "src/a.rs", "line": 23, "side": "RIGHT", "quote": "", "body": "both on pr", "diff": "Both" },
            { "path": "src/a.rs", "line": 20, "side": "LEFT", "quote": "", "body": "both removed", "diff": "Both" },
            { "path": "src/a.rs", "line": 2, "side": "RIGHT", "quote": "", "body": "both mixed", "diff": "Both" },
            { "path": "src/a.rs", "line": 9, "side": "RIGHT", "quote": "", "body": "single" },
        ],
    }))
    .unwrap();
    let github = to_github_comments(&submission.comments, &parse_diff(BOTH), &parse_diff(LOCAL));
    let github: Vec<(&str, u64, &str)> = github
        .iter()
        .map(|c| (c.body.as_str(), c.line, c.side.as_str()))
        .collect();
    assert_eq!(
        github,
        [
            ("pr", 21, "RIGHT"),
            ("both on pr", 21, "RIGHT"),
            ("both removed", 20, "LEFT")
        ]
    );
}

fn load_with_local(
    local: &str,
    thread: &serde_json::Value,
    selected: Option<SelectedDiff>,
) -> serde_json::Value {
    let pr = PrRef {
        owner: "o".to_owned(),
        name: "r".to_owned(),
        number: 7,
    };
    build_named_load(NamedLoad {
        name: "fix-login",
        branch: "fix-login",
        base: "origin/main",
        pushed: "origin/fix-login",
        pr: &pr,
        local: WorktreeDiff {
            diff: local.to_owned(),
            images: Vec::new(),
        },
        both: (!local.is_empty()).then(|| WorktreeDiff {
            diff: BOTH.to_owned(),
            images: Vec::new(),
        }),
        pr_diff: PR.to_owned(),
        threads: vec![thread.clone()],
        selected,
    })
}

#[test]
fn an_open_pr_loads_pr_local_and_both_diffs() {
    let thread = json!({ "id": "T1", "path": "src/a.rs", "line": 21, "side": "RIGHT" });
    let load = load_with_local(LOCAL, &thread, None);
    assert_eq!(load["version"], 2);
    assert!(load["selected"].is_null());
    assert_eq!(
        load["mode"]["events"],
        json!(["COMMENT", "APPROVE", "REQUEST_CHANGES"])
    );
    assert_eq!(
        load["mode"]["outputs"],
        json!({ "stdout": "omp", "submit": "GitHub" })
    );
    assert_eq!(load["link"]["url"], "https://github.com/o/r/pull/7");
    let diffs = load["diffs"].as_array().unwrap();
    let names: Vec<&str> = diffs.iter().filter_map(|d| d["name"].as_str()).collect();
    assert_eq!(names, ["PR", "Local", "Both"]);
    assert_eq!(diffs[1]["refs"]["base"], "origin/fix-login");
    assert!(diffs[1].get("threads").is_none());
    assert_eq!(
        diffs[2]["origins"],
        json!([
            { "path": "src/a.rs", "hunk": 0, "origin": "Local + PR" },
            { "path": "src/a.rs", "hunk": 1, "origin": "PR" },
        ])
    );
    assert_eq!(diffs[2]["threads"][0]["line"], 23);
    assert_eq!(diffs[0]["threads"], json!([thread]));
    assert_eq!(
        diffs[0]["refs"],
        json!({ "head": "fix-login", "base": "origin/main" })
    );
}

#[test]
fn an_open_pr_without_local_changes_loads_only_the_pr_diff() {
    let thread = json!({ "id": "T1", "path": "src/a.rs", "line": 21, "side": "RIGHT" });
    let load = load_with_local("", &thread, None);
    let names: Vec<&str> = load["diffs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["name"].as_str())
        .collect();
    assert_eq!(names, ["PR"]);
}

#[test]
fn the_selected_diff_is_sent_only_when_loaded() {
    let thread = json!({ "id": "T1", "path": "src/a.rs", "line": 21, "side": "RIGHT" });
    let load = load_with_local(LOCAL, &thread, Some(SelectedDiff::Both));
    assert_eq!(load["selected"], "Both");
    let load = load_with_local("", &thread, Some(SelectedDiff::Both));
    assert!(load["selected"].is_null());
}

fn run_git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn commit_file(repo: &Path, path: &str, content: &str) -> String {
    fs::write(repo.join(path), content).unwrap();
    run_git(repo, &["add", path]);
    run_git(repo, &["commit", "--quiet", "-m", path]);
    run_git(repo, &["rev-parse", "HEAD"])
}

#[test]
fn a_pr_head_missing_locally_is_fetched_from_origin() {
    let dir = tempfile::tempdir().unwrap();
    let origin = dir.path().join("origin.git");
    let pusher = dir.path().join("pusher");
    let worktree = dir.path().join("worktree");
    run_git(
        dir.path(),
        &["init", "--quiet", "--bare", origin.to_str().unwrap()],
    );
    run_git(
        dir.path(),
        &[
            "clone",
            "--quiet",
            origin.to_str().unwrap(),
            pusher.to_str().unwrap(),
        ],
    );
    commit_file(&pusher, "a.txt", "one\n");
    run_git(
        &pusher,
        &["push", "--quiet", "origin", "HEAD:refs/heads/fix"],
    );
    run_git(
        dir.path(),
        &[
            "clone",
            "--quiet",
            origin.to_str().unwrap(),
            worktree.to_str().unwrap(),
        ],
    );
    let head = commit_file(&pusher, "a.txt", "two\n");
    run_git(
        &pusher,
        &["push", "--quiet", "origin", "HEAD:refs/heads/fix"],
    );
    let git = GitCli::new(GitDeadlines::default());
    let found = find_pr_head(&git, &worktree, &head).ok();
    assert_eq!(found.as_deref(), Some(head.as_str()));
    assert_eq!(
        run_git(&worktree, &["show", &format!("{head}:a.txt")]),
        "two"
    );
}

#[test]
fn a_single_diff_old_image_follows_the_current_head() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    run_git(&repo, &["init", "--quiet"]);
    let state = StateDir::new(dir.path().join("state"));
    let git = GitCli::new(GitDeadlines::default());
    let review = WorktreeReview {
        worktree: &repo,
        untracked: &[],
        branch: "main".to_owned(),
        base: "main".to_owned(),
        name: "main".to_owned(),
    };
    let old_image = |content: &str| {
        fs::write(repo.join("a.svg"), content).unwrap();
        let from = find_from(&git, &review, true).ok().unwrap();
        let images = build_images(&git, &state, &repo, &[], &from).ok().unwrap();
        fs::read_to_string(images[0]["old"].as_str().unwrap()).unwrap()
    };
    commit_file(&repo, "a.svg", "<svg>1</svg>");
    assert_eq!(old_image("<svg>edited</svg>"), "<svg>1</svg>");
    commit_file(&repo, "a.svg", "<svg>2</svg>");
    assert_eq!(old_image("<svg>edited</svg>"), "<svg>2</svg>");
}

#[test]
fn images_are_found_by_extension_whatever_its_case() {
    let found: Vec<&str> = [
        "a.png",
        "b.JPG",
        "c.jpeg",
        "d.Gif",
        "e.webp",
        "icons/f.SVG",
        "g.bmp",
        "png",
        "h.png.txt",
        ".png",
    ]
    .into_iter()
    .filter(|path| is_image(path))
    .collect();
    assert_eq!(
        found,
        ["a.png", "b.JPG", "c.jpeg", "d.Gif", "e.webp", "icons/f.SVG"]
    );
}
