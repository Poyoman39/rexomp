use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use serde_json::{Value, json};

use super::Dashboard;
use crate::data::SourceData;
use crate::def::{DEFAULT, Definitions, LayerText};
use crate::text::{self, plain};

mod buttons;
mod input;
mod selection;
mod subagents;
mod views;

const NOW: u64 = 1_764_590_400_000;

fn records(value: Value) -> SourceData {
    serde_json::from_value(json!({ "items": value })).unwrap()
}

fn master() -> Dashboard {
    let def = Definitions::load(&[LayerText {
        file: None,
        text: DEFAULT.to_owned(),
    }])
    .unwrap();
    let mut dash = Dashboard::new(def, "master", "demo");
    dash.set_data(
        "builtin:rexomp_tabs.active",
        records(json!([
            {"slug": "fix-login", "name": "fix-login", "status": "working", "group": "Working", "dot": "●",
             "pr_state": "OPEN", "tab": "open", "age": 754, "model": "anthropic/claude-opus-4-5-20251101",
             "activity": "Running the tests", "rexomp_tab": "session:s|window:1", "created_at": 1},
            {"slug": "add-export", "name": "add-export", "status": "waiting", "group": "Waiting", "dot": "●",
             "pr_state": null, "tab": "open", "age": 8040, "model": "sonnet-4-5", "activity": "Waits for your answer",
             "rexomp_tab": "session:s|window:2", "created_at": 2},
        ])),
    );
    dash.set_data(
        "builtin:rexomp_tabs.done_week",
        records(json!([
            {"slug": "bump-deps", "name": "bump-deps", "dot": "●", "pr_state": "MERGED", "result": "success",
             "age": 3600, "model": "opus-4-5", "rexomp_tab": "session:s|window:3", "wrapped_at": 5},
        ])),
    );
    let mut usage: SourceData = serde_json::from_value(json!({
        "items": [
            {"card": "anthropic#0", "provider": "Anthropic", "status": "ok", "label": "Claude 5 Hour",
             "pct": 42.0, "resets_at": NOW + 8_040_000},
            {"card": "anthropic#0", "provider": "Anthropic", "status": "warning", "label": "Claude 7 Day",
             "pct": 87.0, "resets_at": NOW + 561_600_000},
            {"card": "openai-codex#0", "provider": "OpenAI Codex", "status": "ok", "label": "7 days",
             "pct": 6.0, "resets_at": NOW + 259_200_000},
            {"card": "google-antigravity#0", "provider": "Google AI Ultra", "status": "ok",
             "label": "Monthly allowance", "pct": 0.0, "resets_at": null},
        ],
        "fetched_at": NOW - 120_000,
    }))
    .unwrap();
    usage.stale = false;
    dash.set_data("plugin:usage/all", usage);
    dash.set_data(
        "builtin:prs",
        serde_json::from_value(json!({"meta": {"open": 1}})).unwrap(),
    );
    dash.set_data(
        "builtin:core.health",
        records(json!([{"online": true, "pending": 0, "banner": "", "held": 0, "version": "1.29.0", "latest": null}])),
    );
    dash.set_data(
        "builtin:system.stats",
        serde_json::from_value(json!({"meta": {"cpu": 12, "ram": 34, "ssd": 56}})).unwrap(),
    );
    dash
}

fn render(dash: &mut Dashboard, width: u16, height: u16) -> String {
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    dash.render(area, &mut buf, NOW);
    for y in 0..height {
        let line: String = (0..width)
            .map(|x| buf.cell((x, y)).map_or(" ", |c| c.symbol()))
            .collect();
        assert!(
            text::width(&line) <= usize::from(width),
            "row {y} too wide: {line:?}"
        );
    }
    plain(&buf)
}

fn work_pane() -> Dashboard {
    let def = Definitions::load(&[LayerText {
        file: None,
        text: DEFAULT.to_owned(),
    }])
    .unwrap();
    let mut dash = Dashboard::new(def, "rexomp_tab", "demo");
    let data = |value: Value| -> SourceData { serde_json::from_value(value).unwrap() };
    dash.set_data(
        "builtin:rexomp_tab.task",
        data(json!({"items": [{"line": "Fix the login redirect loop on expired sessions."}],
            "meta": {"kind": "[Fix]", "title": "Fix login", "branch": "fix-login", "slug": "fix-login",
                "block": "block:w", "worktree": "/w/fix-login", "base": "origin/main",
                "editor_label": "Open in Zed", "editor_kind": "editor", "review_kind": "review", "editor_ready": true}})),
    );
    dash.set_data(
        "builtin:rexomp_tab.upstream",
        data(json!({"meta": {"branch": "fix-login", "upstream": "origin/fix-login", "ahead": 2, "behind": 0}})),
    );
    dash.set_data(
        "builtin:rexomp_tab.pr",
        data(
            json!({"meta": {"checked": true, "url": "https://github.com/o/r/pull/7", "number": 7,
            "summary": "PR #7 open · checks ✔", "threads": 0}}),
        ),
    );
    dash.set_data(
        "builtin:agent.todo",
        data(json!({"items": [
            {"mark": "✔", "content": "Reproduce", "status": "completed"},
            {"mark": "▶", "content": "Fix the redirect", "status": "in_progress"},
            {"mark": "○", "content": "Report", "status": "pending"}],
            "meta": {"progress": "1/3"}})),
    );
    dash.set_data(
        "builtin:git.commits",
        data(json!({"items": [{"hash": "acf5e3e", "subject": "fix(auth): keep the session", "pushed": false},
            {"hash": "5b58c0e", "subject": "test(auth): expired sessions", "pushed": true}],
            "meta": {"count": 2, "stat": "3 files changed, 40 insertions(+), 2 deletions(-)", "behind": 3, "base": "origin/main"}})),
    );
    dash.set_data("builtin:git.status", data(json!({"items": []})));
    dash.set_data(
        "builtin:rexomp_tab.tasks",
        data(json!({"items": [{"label": "dev", "command": "npm run dev", "pin": 1, "cwd": "/w/fix-login"},
            {"label": "test", "command": "npm test", "pin": null, "cwd": "/w/fix-login"}]})),
    );
    dash
}

fn build_colored_worktrees() -> Dashboard {
    let panel = r#"[[views.master.layouts]]
when = "true"
root = { col = ["worktrees"] }

[sources.worktrees]
command = ["true"]

[panels.worktrees]
title = "Worktrees"
widget = "table"
source = "command:worktrees"
row_action = { action = "open_url", target = "{url}" }
columns = [
  { field = "branch", format = "  {}", style = "bold light-green" },
  { field = "usage", format = " {}", style = "dark-gray" },
  { field = "behind", format = " ↓{}", style = "yellow" },
]
"#;
    let def = Definitions::load(&[
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        },
        LayerText {
            file: None,
            text: panel.to_owned(),
        },
    ])
    .unwrap();
    let mut dash = Dashboard::new(def, "master", "demo");
    dash.set_data(
        "command:worktrees",
        records(json!([
            {"branch": "feat/one", "usage": "1.2M tokens", "behind": 4, "url": "https://x/1"},
            {"branch": "feat/two", "usage": "3.4M tokens", "behind": 2, "url": "https://x/2"},
        ])),
    );
    dash
}

fn find_row(screen: &str, text: &str) -> (u16, String) {
    let y = screen.lines().position(|l| l.contains(text)).unwrap();
    (y as u16, screen.lines().nth(y).unwrap().to_owned())
}

#[test]
fn pr_section_without_feedback_draws_only_its_header() {
    let mut dash = work_pane();
    dash.set_data(
        "builtin:rexomp_tab.pr",
        serde_json::from_value(json!({"meta": {"checked": true, "url": "https://github.com/o/r/pull/7",
            "number": 7, "state": "open", "feedbacks_total": 1, "feedbacks_plural": false, "feedbacks_open": 0}}))
        .unwrap(),
    );
    let screen = render(&mut dash, 60, 40);
    let lines: Vec<&str> = screen.lines().collect();
    let at = lines
        .iter()
        .position(|line| line.contains("PR #7"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(
        lines[at].contains("PR #7 p█ · open · 1 feedback, 0 open"),
        "{screen}"
    );
    assert!(lines[at + 1].trim().is_empty(), "{screen}");
    assert!(lines[at + 2].starts_with("Work"), "{screen}");
}

#[test]
fn pr_section_title_shows_the_checks_after_the_state() {
    let mut dash = work_pane();
    dash.set_data(
        "builtin:rexomp_tab.pr",
        serde_json::from_value(
            json!({"meta": {"checked": true, "url": "https://github.com/o/r/pull/7",
            "number": 7, "state": "open", "checks_title": "checks ⏳ 3/7",
            "feedbacks_total": 2, "feedbacks_plural": true, "feedbacks_open": 1}}),
        )
        .unwrap(),
    );
    let screen = render(&mut dash, 80, 40);
    assert!(
        screen.contains("PR #7 p█ · open · checks ⏳ 3/7 · 2 feedbacks, 1 open"),
        "{screen}"
    );
}

fn icon_rows(name: &str) -> Dashboard {
    let panel = r#"[[views.master.layouts]]
when = "true"
root = { col = ["rows"] }

[sources.rows]
command = ["true"]

[panels.rows]
title = "Rows"
widget = "table"
source = "command:rows"
row_icons = [{ key = "g", kind = "browser", action = "open_url", target = "{url}" }]
columns = [{ field = "name" }]
"#;
    let def = Definitions::load(&[
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        },
        LayerText {
            file: None,
            text: panel.to_owned(),
        },
    ])
    .unwrap();
    let mut dash = Dashboard::new(def, "master", "demo");
    dash.set_data(
        "command:rows",
        records(json!([{"name": name, "url": "https://x/1"}])),
    );
    dash
}

#[test]
fn icon_only_row_icon_keeps_a_blank_cell_after_the_text() {
    let screen = render(&mut icon_rows("short"), 30, 6);
    assert!(
        find_row(&screen, "short").1.contains("│short █"),
        "{screen}"
    );
    let screen = render(
        &mut icon_rows("a very long name that must be truncated"),
        30,
        6,
    );
    assert!(
        find_row(&screen, "a very")
            .1
            .contains("│a very long name that m… █"),
        "{screen}"
    );
}
