use std::collections::HashMap;
use std::time::{Duration, Instant};

use rexomp_agent::AgentKind;
use rexomp_proto::rpc::AgentReport;
use rexomp_tui::def::{DEFAULT, Definitions, LayerText};
use toml_edit::DocumentMut;

use super::apply::get_missing_panels;
use super::cache::Tails;
use super::host::DashHost;
use super::watch::Spacing;
use crate::cli::trigger::{Broken, Listed, Listing};
use serde_json::json;

#[test]
fn only_a_newer_installed_version_is_reported() {
    let running = rexomp_domain::update::Version::new(1, 52, 0);
    let newer = |output: &str| DashHost::parse_newer_install(output, &running);
    assert_eq!(
        newer("rexomp 1.53.0 — Happy Hadrosaurus\n"),
        Some("1.53.0".to_owned())
    );
    assert_eq!(newer("rexomp 1.52.0 — Happy Hadrosaurus\n"), None);
    assert_eq!(newer("rexomp 1.51.2 — Happy Hadrosaurus\n"), None);
    assert_eq!(
        newer("rexomp 1.53.0 — Happy Hadrosaurus\n\x1b[38;2;1;2;3m▀\x1b[0m\n"),
        Some("1.53.0".to_owned())
    );
    assert_eq!(newer("garbage"), None);
}

#[test]
fn a_newer_core_version_is_offered_as_latest() {
    let running = rexomp_domain::update::Version::new(1, 52, 0);
    let checked = rexomp_domain::update::Version::new(1, 53, 0);
    assert_eq!(
        DashHost::get_latest(&running, None, Some("1.53.1")),
        Some("1.53.1".to_owned())
    );
    assert_eq!(DashHost::get_latest(&running, None, Some("1.52.0")), None);
    assert_eq!(DashHost::get_latest(&running, None, Some("1.51.0")), None);
    assert_eq!(
        DashHost::get_latest(&running, Some(checked.clone()), Some("1.54.0")),
        Some("1.54.0".to_owned())
    );
    assert_eq!(
        DashHost::get_latest(&running, Some(checked), Some("garbage")),
        Some("1.53.0".to_owned())
    );
}

#[test]
fn the_review_message_covers_only_open_threads() {
    let thread = |path: &str, comments: &[(&str, &str)]| {
        let nodes: Vec<_> = comments
            .iter()
            .map(|(login, body)| json!({"author": {"login": login}, "body": body, "pullRequestReview": {"state": "COMMENTED"}}))
            .collect();
        json!({"isResolved": false, "isOutdated": false, "path": path, "line": 1, "comments": {"nodes": nodes}})
    };
    let answered = thread("a.rs", &[("bob", "fix a"), ("me", "done")]);
    assert_eq!(
        DashHost::build_review(&json!({"viewer": "me", "threads": [answered.clone()]})),
        (0, 0, None)
    );
    let open = thread("b.rs", &[("bob", "fix b")]);
    assert_eq!(
        DashHost::build_review(&json!({"viewer": "me", "threads": [answered, open]})),
        (
            1,
            1,
            Some(
                "Fix these unresolved review comments on the pull request: b.rs:1: fix b"
                    .to_owned()
            )
        )
    );
}

#[test]
fn the_checks_title_counts_pending_checks_and_a_failure_wins() {
    let checks = |results: &[&str]| {
        DashHost::build_checks(rexomp_domain::checks::Checks::tally(
            results.iter().copied(),
        ))
    };
    assert_eq!(
        checks(&["SUCCESS", "IN_PROGRESS", "", "SKIPPED"]),
        (Some("checks …"), Some("checks ⏳ 2/4".to_owned()))
    );
    assert_eq!(
        checks(&["FAILURE", "IN_PROGRESS"]),
        (Some("checks ✖"), Some("checks ❌".to_owned()))
    );
    assert_eq!(
        checks(&["SUCCESS", "NEUTRAL"]),
        (Some("checks ✔"), Some("checks ✅".to_owned()))
    );
    assert_eq!(checks(&[]), (None, None));
}

#[test]
fn a_thread_is_classified_by_resolution_review_state_badge_and_last_author() {
    let thread = |resolved: bool, outdated: bool, state: &str, comments: &[(&str, &str)]| {
        let nodes: Vec<_> = comments
            .iter()
            .map(|(login, body)| json!({"author": {"login": login}, "body": body, "pullRequestReview": {"state": state}}))
            .collect();
        json!({"isResolved": resolved, "isOutdated": outdated, "comments": {"nodes": nodes}})
    };
    let classify = |t: &serde_json::Value| DashHost::classify_thread(t, "me");
    let badge = "[![issue(blocking)](https://img.shields.io/badge/x)](https://pullpo.io/cc?l=issue&d=blocking) Fix it";
    assert_eq!(
        classify(&thread(true, true, "CHANGES_REQUESTED", &[("bob", "x")])),
        ("resolved", "resolved")
    );
    assert_eq!(
        classify(&thread(false, true, "CHANGES_REQUESTED", &[("bob", "x")])),
        ("outdated", "outdated")
    );
    assert_eq!(
        classify(&thread(
            false,
            false,
            "CHANGES_REQUESTED",
            &[("bob", "x"), ("me", "ok")]
        )),
        ("answered", "blocking")
    );
    assert_eq!(
        classify(&thread(
            false,
            false,
            "COMMENTED",
            &[("bob", badge), ("me", "ok")]
        )),
        ("answered", "blocking")
    );
    assert_eq!(
        classify(&thread(
            false,
            false,
            "COMMENTED",
            &[("bob", "x"), ("me", "ok")]
        )),
        ("answered", "answered")
    );
    assert_eq!(
        classify(&thread(
            false,
            false,
            "COMMENTED",
            &[("me", "x"), ("bob", "no")]
        )),
        ("open", "open")
    );
    assert_eq!(
        DashHost::classify_review(&json!({"state": "CHANGES_REQUESTED", "body": "Redo"})),
        Some("blocking")
    );
    assert_eq!(
        DashHost::classify_review(&json!({"state": "CHANGES_REQUESTED", "body": " "})),
        None
    );
    assert_eq!(
        DashHost::classify_review(&json!({"state": "APPROVED", "body": "Nice"})),
        None
    );
}

fn collect(tails: &Tails<Vec<String>>, path: &std::path::Path) -> Vec<String> {
    tails
        .scan(path, |seen, line| seen.push(line.to_owned()))
        .unwrap()
}

#[test]
fn a_tail_reads_only_whole_new_lines_and_starts_over_when_the_file_shrinks() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("t.jsonl");
    let tails = Tails::new(u64::MAX);
    std::fs::write(&path, "a\nb\npart").unwrap();
    assert_eq!(collect(&tails, &path), ["a", "b"]);

    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    std::io::Write::write_all(&mut file, b"ial\nc\n").unwrap();
    assert_eq!(collect(&tails, &path), ["a", "b", "partial", "c"]);
    assert_eq!(collect(&tails, &path), ["a", "b", "partial", "c"]);

    std::fs::write(&path, "x\n").unwrap();
    assert_eq!(collect(&tails, &path), ["x"]);
}

#[test]
fn a_first_read_of_a_long_file_starts_at_the_first_whole_line_of_its_window() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("t.jsonl");
    std::fs::write(&path, "aaaa\nbb\ncc\n").unwrap();
    assert_eq!(collect(&Tails::new(5), &path), ["cc"]);
}

fn images(agent: AgentKind, lines: &[serde_json::Value]) -> Vec<serde_json::Value> {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("t.jsonl");
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(&path, text).unwrap();
    DashHost::report_images(&Tails::new(u64::MAX), agent, &path)
}

#[test]
fn claude_s_screenshots_are_the_images_of_its_last_reply_naming_some() {
    let reply = |text: &str| {
        json!({"type": "assistant", "message": {"role": "assistant", "content": [
            {"type": "text", "text": text}
        ]}})
    };
    assert_eq!(
        images(
            AgentKind::Claude,
            &[
                reply("First: /tmp/old.png"),
                reply("Before `/tmp/a.PNG`, after ![the page](./shots/b.jpg)"),
                reply("All done, the .png files are ready."),
                json!({"type": "user", "message": {"role": "user", "content": "see /tmp/mine.png"}}),
            ]
        ),
        [
            json!({"path": "/tmp/a.PNG", "name": "a.PNG"}),
            json!({"path": "./shots/b.jpg", "name": "b.jpg"})
        ]
    );
}

#[test]
fn codex_s_screenshots_are_the_images_of_its_last_reply_naming_some() {
    let item = |kind: &str, text: &str| {
        json!({"type": "event_msg", "payload": {"type": "item_completed", "item": {
            "type": kind, "content": [{"type": "Text", "text": text}]
        }}})
    };
    assert_eq!(
        images(
            AgentKind::Codex,
            &[
                item("AgentMessage", "First: /tmp/old.png"),
                item("AgentMessage", "After: ![the page](./shots/b.PNG)"),
                item("AgentMessage", "All done."),
                item("UserMessage", "see /tmp/mine.png"),
            ]
        ),
        [json!({"path": "./shots/b.PNG", "name": "b.PNG"})]
    );
}

#[test]
fn agy_s_screenshots_are_the_images_of_its_last_reply_naming_some() {
    let line = |kind: &str, text: &str| json!({"type": kind, "status": "DONE", "content": text});
    assert_eq!(
        images(
            AgentKind::Agy,
            &[
                line("PLANNER_RESPONSE", "First: /tmp/old.png"),
                line(
                    "PLANNER_RESPONSE",
                    "After `/tmp/shots/b.PNG` ([b](file:///tmp/shots/b.PNG))"
                ),
                line("PLANNER_RESPONSE", "All done."),
                line("USER_INPUT", "see /tmp/mine.png"),
            ]
        ),
        [json!({"path": "/tmp/shots/b.PNG", "name": "b.PNG"})]
    );
}

#[test]
fn an_idle_agent_does_not_show_the_last_tool_it_named() {
    let report = |state: &str, activity: &str| AgentReport {
        state: Some(state.to_owned()),
        activity: Some(activity.to_owned()),
        ..AgentReport::default()
    };
    let shown = |status: &str, report: &AgentReport| {
        DashHost::reported_activity(status, Some(report)).to_owned()
    };
    assert_eq!(shown("idle", &report("idle", "cargo test")), "Idle");
    assert_eq!(
        shown("working", &report("idle", "cargo test")),
        "cargo test"
    );
    assert_eq!(
        shown("working", &report("working", "cargo test")),
        "cargo test"
    );
    assert_eq!(shown("idle", &report("idle", "")), "Idle");
    assert_eq!(DashHost::reported_activity("idle", None), "");
}

#[test]
fn omp_s_screenshots_are_the_images_of_its_last_report_not_of_its_replies() {
    let message = |content: serde_json::Value| json!({"type": "message", "message": {"role": "assistant", "content": [content]}});
    assert_eq!(
        images(
            AgentKind::Omp,
            &[
                message(json!({"type": "toolCall", "name": "write", "arguments": {
                    "path": "agent://Main", "content": "Shot: `/tmp/a.png`, (/tmp/b.jpeg)"
                }})),
                message(json!({"type": "text", "text": "See /tmp/c.png, sent to agent://Main"})),
            ]
        ),
        [
            json!({"path": "/tmp/a.png", "name": "a.png"}),
            json!({"path": "/tmp/b.jpeg", "name": "b.jpeg"})
        ]
    );
}

#[test]
fn porcelain_v2_entries_read_as_v1_codes() {
    let entry = DashHost::status_entry;
    assert_eq!(
        entry("1 M. N... 100644 100644 100644 abc abc src/a b.rs"),
        Some(('M', ' ', "src/a b.rs".to_owned()))
    );
    assert_eq!(
        entry("2 R. N... 100644 100644 100644 abc abc R100 new.rs\told.rs"),
        Some(('R', ' ', "old.rs -> new.rs".to_owned()))
    );
    assert_eq!(
        entry("u UU N... 100644 100644 100644 100644 a b c both.rs"),
        Some(('U', 'U', "both.rs".to_owned()))
    );
    assert_eq!(entry("? new dir/"), Some(('?', '?', "new dir/".to_owned())));
    assert_eq!(entry("# branch.head main"), None);
}

#[test]
fn the_triggers_source_lists_each_trigger_then_each_file_that_does_not_load() {
    let source = DashHost::triggers(Listing {
        triggers: vec![Listed {
            id: "pr-reviews".to_owned(),
            source: "builtin:github.pr_review",
            action: "spawn",
            every: "2m".to_owned(),
            file: "triggers/pr-reviews.toml".to_owned(),
            temp: false,
            last_run_ms: Some(42),
            next_run_ms: Some(120_042),
            last_error: Some("gh: timed out".to_owned()),
            seen: Some(3),
            fired: 2,
            events: vec![
                rexomp_store::triggers::FiredEvent {
                    at_ms: 90,
                    title: "Fix login redirect".to_owned(),
                    target: "review-pr-22360".to_owned(),
                },
                rexomp_store::triggers::FiredEvent {
                    at_ms: 60,
                    title: "Typo in README".to_owned(),
                    target: "master".to_owned(),
                },
            ],
        }],
        errors: vec![Broken {
            id: "slack".to_owned(),
            file: "triggers/slack.toml".to_owned(),
            error: "unknown source".to_owned(),
        }],
    });
    let rows = source
        .items
        .iter()
        .map(|item| serde_json::Value::Object(item.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            serde_json::json!({
                "id": "pr-reviews", "source": "builtin:github.pr_review", "action": "spawn", "every": "2m",
                "file": "triggers/pr-reviews.toml", "last_run": 42, "next_run": 120_042, "error": "gh: timed out", "seen": 3, "fired": 2,
            }),
            serde_json::json!({ "event_at": 90, "event_title": "Fix login redirect", "event_target": "review-pr-22360" }),
            serde_json::json!({ "event_at": 60, "event_title": "Typo in README", "event_target": "master" }),
            serde_json::json!({ "id": "slack", "file": "triggers/slack.toml", "error": "unknown source" }),
        ]
    );
}

#[test]
fn a_customized_master_view_misses_the_unrecorded_panels_newer_than_the_first_release() {
    let user = "[views.master]\npanes = [\"status\", \"active\", \"done\"]\n\n[[views.master.layouts]]\nwhen = \"true\"\nroot = { col = [\"status\", \"active\", \"done\"] }\n";
    let def = Definitions::load(&[
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        },
        LayerText {
            file: None,
            text: user.to_owned(),
        },
    ])
    .unwrap();
    let docs = [user.parse::<DocumentMut>().unwrap()];
    let ids = |recorded: &[(&str, u32)]| {
        let recorded = recorded
            .iter()
            .map(|(id, revision)| ((*id).to_owned(), *revision))
            .collect::<HashMap<_, _>>();
        get_missing_panels(&docs, &def.views["master"], &recorded)
            .iter()
            .map(|panel| panel.id)
            .collect::<Vec<_>>()
    };
    assert!(ids(&[]).contains(&"version"));
    assert!(!ids(&[("version", 1)]).contains(&"version"));
    assert!(!ids(&[]).contains(&"deploy"));
    assert!(!ids(&[]).contains(&"children"));
}

#[test]
fn whats_new_groups_settings_and_templates_since_the_seen_version_and_nothing_on_a_first_run() {
    assert!(DashHost::setup_new(None, &[]).items.is_empty());
    let data = DashHost::setup_new(Some("0.9.0"), &[]);
    let count = |group: &str| {
        data.items
            .iter()
            .filter(|item| item["group"] == group)
            .count()
    };
    assert_eq!(data.meta["settings"], count("Settings"));
    assert_eq!(data.meta["templates"], count("Templates"));
    assert_eq!(count("Settings") + count("Templates"), data.items.len());
    assert_eq!(data.meta["seen"], "0.9.0");
    assert!(
        data.items
            .iter()
            .any(|item| item["group"] == "Templates" && item["name"] == "worktrees")
    );
    assert!(data.items.iter().any(|item| {
        item["group"] == "Settings"
            && item["name"] == "user.name"
            && item["description"]
                .as_str()
                .is_some_and(|text| text.starts_with("Your name"))
    }));
    let other = rexomp_config::keys()
        .into_iter()
        .filter(|key| key.choice == rexomp_config::Choice::Other)
        .map(|key| key.path)
        .collect::<Vec<_>>();
    assert!(!other.is_empty());
    assert!(data.items.iter().all(|item| {
        item["group"] != "Settings" || !other.iter().any(|path| item["name"] == path.as_str())
    }));
    assert!(
        DashHost::setup_new(Some(env!("CARGO_PKG_VERSION")), &[])
            .items
            .is_empty()
    );
}

fn tab(slug: &str, parent: Option<&str>) -> rexomp_domain::state::RexompTab {
    serde_json::from_value(serde_json::json!({
        "slug": slug, "type": "Fix", "title": slug, "branch": slug, "base": "origin/main",
        "worktree": format!("/w/{slug}"), "location_policy": "sibling", "status": "active",
        "created_at": 1, "parent": parent,
    }))
    .unwrap()
}

#[test]
fn children_follow_their_parent_in_its_group_and_an_orphan_keeps_its_place() {
    let (a, b) = (tab("a", None), tab("b", None));
    let (b1, b2, orphan) = (
        tab("b1", Some("b")),
        tab("b2", Some("b")),
        tab("x1", Some("x")),
    );
    fn row<'a>(
        w: &'a rexomp_domain::state::RexompTab,
        group: &str,
    ) -> (&'a rexomp_domain::state::RexompTab, serde_json::Value) {
        (w, serde_json::json!({"slug": w.slug, "group": group}))
    }
    let nested = DashHost::nest(vec![
        row(&b2, "Waiting"),
        row(&a, "Working"),
        row(&orphan, "Open"),
        row(&b, "Finished"),
        row(&b1, "Working"),
    ]);
    let seen: Vec<(&str, &str)> = nested
        .iter()
        .map(|(w, row)| (w.slug.as_str(), row["group"].as_str().unwrap()))
        .collect();
    assert_eq!(
        seen,
        [
            ("a", "Working"),
            ("x1", "Open"),
            ("b", "Finished"),
            ("b2", "Finished"),
            ("b1", "Finished"),
        ]
    );
    assert_eq!(DashHost::listed_name(&b1), "↳ [Fix] b1");
    assert_eq!(DashHost::listed_name(&b), "[Fix] b");
}

#[test]
fn an_in_place_row_has_no_branch_or_pr_even_when_the_main_checkout_has_one() {
    let entry = |path: &str, branch: &str| rexomp_domain::ports::WorktreeEntry {
        path: path.into(),
        branch: Some(branch.to_owned()),
        head: None,
        bare: false,
        prunable: false,
    };
    let worktrees = [entry("/w", "main"), entry("/w/a", "fix/a")];
    let pr = |number: u64, head: &str| rexomp_domain::ports::Pr {
        number,
        state: rexomp_domain::ports::PrState::Open,
        url: String::new(),
        title: String::new(),
        head: head.to_owned(),
        is_draft: false,
        review_decision: String::new(),
        updated_at: String::new(),
        checks: rexomp_domain::checks::Checks::default(),
    };
    let prs = std::collections::BTreeMap::from([
        ("main".to_owned(), Some(pr(1, "main"))),
        ("fix/a".to_owned(), Some(pr(2, "fix/a"))),
    ]);
    let worktree_tab = tab("a", None);
    let mut in_place = tab("b", None);
    in_place.worktree = "/w".to_owned();
    in_place.branch = String::new();
    in_place.base = String::new();
    in_place.in_place = true;
    let row = |w: &rexomp_domain::state::RexompTab| {
        let branch = DashHost::own_branch(w, &worktrees);
        (
            branch.to_owned(),
            DashHost::get_pr_number(&prs, branch),
            DashHost::pr_state(&prs, branch),
        )
    };
    assert_eq!(
        row(&worktree_tab),
        ("fix/a".to_owned(), json!("#2"), json!("OPEN"))
    );
    assert_eq!(
        row(&in_place),
        (
            String::new(),
            serde_json::Value::Null,
            serde_json::Value::Null
        )
    );
}

#[test]
fn a_child_s_last_report_is_its_newest_one_in_any_inbox_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = rexomp_store::paths::StateDir::new(tmp.path().join("state"));
    let target = rexomp_store::inbox::InboxTarget::Tab("parent".to_owned());
    let root = target.root(&dir).unwrap();
    let post = |dir: &str, id: &str, kind: &str, from: &str, text: &str| {
        let dir = root.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let message = serde_json::json!({"id": id, "kind": kind, "from": from, "text": text});
        std::fs::write(dir.join(format!("{id}.json")), message.to_string()).unwrap();
    };
    post("done", "01A", "report", "c1", "PR #8 opened");
    post("done", "01B", "report", "c2", "blocked on\n  the API");
    post("held/block-1", "01C", "report", "c1", "PR #8 merged");
    post("new", "01D", "wrap", "c1", "wrapped");
    post("new", "01E", "report", "other", "not a child");
    let messages = rexomp_store::inbox::Inbox::newest_in(&dir, &target).unwrap();
    let reports = DashHost::last_reports(messages, &["c1", "c2", "c3"]);
    assert_eq!(reports.len(), 2);
    assert_eq!(reports["c1"], "PR #8 merged");
    assert_eq!(reports["c2"], "blocked on the API");
}

#[test]
fn a_burst_runs_at_once_then_once_per_gap_and_never_loses_its_last_change() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut spacing = Spacing::new(Duration::from_secs(1));
    assert!(!spacing.take(at(0)) && spacing.wait(at(0)).is_none());
    let mut runs = Vec::new();
    for ms in (0..=2_500).step_by(100) {
        spacing.ask(at(ms));
        if spacing.take(at(ms)) {
            runs.push(ms);
        }
    }
    assert_eq!(runs, [0, 1_000, 2_000]);
    assert_eq!(spacing.wait(at(2_500)), Some(Duration::from_millis(500)));
    assert!(spacing.take(at(3_000)) && !spacing.take(at(9_000)));
    spacing.ask(at(9_000));
    assert!(spacing.take(at(9_000)));
}
