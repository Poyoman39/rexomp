use serde_json::{Value, json};

use super::{NOW, master, records, render, work_pane};
use crate::dashboard::{Dashboard, Request};
use crate::def::{DEFAULT, Definitions, LayerText};
use crate::text;

#[test]
fn the_default_dashboard_renders_the_eclips_panels_narrow_and_wide() {
    let mut dash = master();
    let narrow = render(&mut dash, 80, 22);
    let lines: Vec<&str> = narrow.lines().collect();
    assert!(lines[0].starts_with(" demo"), "{narrow}");
    assert!(
        lines[0].ends_with("2 active · CPU 12% · RAM 34% · SSD 56%"),
        "{narrow}"
    );
    assert!(lines[1].starts_with(" Rexomp: v1.29.0"), "{narrow}");
    // eclips' btop boxes: every framed line is exactly the pane width, right border included.
    assert_eq!(
        lines[2..=8],
        [
            "╭─¹ active ────────────────────────────────────────────────────────────────────╮",
            "│     rexompTab  pr   tab      age model      activity                         │",
            "│   Working                                                                    │",
            "│ 1 ● fix-login  open open     12m opus-4-5   Running the tests                │",
            "│   Waiting                                                                    │",
            "│ 2 ● add-export -    open    2h14 sonnet-4-5 Waits for your answer            │",
            "╰──────────────────────────────────────────────────────────────────────────────╯",
        ],
        "{narrow}"
    );
    assert_eq!(
        lines[10..=12],
        [
            "│     rexompTab                           pr     result  tab      age model    │",
            "│ 3 ● bump-deps                           merged success         1h00 opus-4-5 │",
            "╰──────────────────────────────────────────────────────────────────────────────╯",
        ],
        "{narrow}"
    );
    assert_eq!(
        lines[13..=19],
        [
            "╭─³ usage ─────────────────────────────────────────────────────────────────────╮",
            "│ ⚠ Anthropic               ✓ OpenAI Codex            ✓ Google AI Ultra        │",
            "│ Claude 5 Hour             7 days                    Monthly allowance        │",
            "│ █████████████  42% 2h14m  ████████████████   6% 3d  ███████████████████   0% │",
            "│ Claude 7 Day                                                                 │",
            "│ █████████████  87% 6d12h                                                     │",
            "╰─ updated 2m ago · c refresh ─────────────────────────────────────────────────╯",
        ],
        "{narrow}"
    );
    for line in &lines[2..=19] {
        assert_eq!(text::width(line), 80, "{line:?}");
    }
    // No deploy.sh: its panel is hidden.
    assert!(!narrow.contains("next deploy"), "{narrow}");

    // Wide: the status line tops the left column, usage is the right column, and the jump hint
    // goes to the last left panel.
    let wide = render(&mut dash, 140, 14);
    let lines: Vec<&str> = wide.lines().collect();
    assert!(lines[0].starts_with(" demo"), "{wide}");
    assert!(lines[1].starts_with(" Rexomp: v1.29.0"), "{wide}");
    assert!(lines[2].starts_with("╭─¹ active ─"), "{wide}");
    let usage_at = lines[0].find("╭─³ usage").unwrap();
    // eclips: usage takes 38% of 140 = 53 columns, so 2 cards a row.
    assert_eq!(text::width(&lines[0][..usage_at]), 87, "{wide}");
    assert!(
        lines[1].ends_with("│ ⚠ Anthropic               ✓ OpenAI Codex          │"),
        "{wide}"
    );
    assert!(
        lines[7].ends_with("│ ✓ Google AI Ultra                                 │"),
        "{wide}"
    );
    assert!(lines[0].ends_with('╮'), "{wide}");
    assert_eq!(text::width(lines[0]), 140, "{wide}");
    assert!(lines[12].starts_with("╰─ ¹⁻⁹ jump ─"), "{wide}");
}

fn meter_lines(items: Value, width: u16) -> Vec<String> {
    let data = records(items);
    let rows: Vec<_> = data.items.iter().collect();
    Dashboard::meters(&rows, width, NOW)
        .iter()
        .map(|row| {
            let line = row.line.plain();
            assert!(text::width(&line) <= usize::from(width), "{line:?}");
            line.trim_end().to_owned()
        })
        .collect()
}

fn providers() -> Value {
    json!([
        {"card": "anthropic#0", "provider": "Anthropic", "status": "ok", "label": "Claude 5 Hour",
         "pct": 42.0, "resets_at": NOW + 8_040_000},
        {"card": "openai-codex#0", "provider": "OpenAI Codex", "status": "ok", "label": "7 days",
         "pct": 6.0, "resets_at": NOW + 259_200_000},
        {"card": "google#0", "provider": "Google AI Ultra", "status": "ok", "label": "Monthly allowance",
         "pct": 0.0},
    ])
}

#[test]
fn usage_cards_take_one_to_three_columns_by_width() {
    assert_eq!(
        meter_lines(providers(), 40),
        [
            " ✓ Anthropic",
            " Claude 5 Hour",
            " ████████████████████████████  42% 2h14m",
            "",
            " ✓ OpenAI Codex",
            " 7 days",
            " ███████████████████████████████   6% 3d",
            "",
            " ✓ Google AI Ultra",
            " Monthly allowance",
            " ██████████████████████████████████   0%",
        ]
    );
    assert_eq!(
        meter_lines(providers(), 64),
        [
            " ✓ Anthropic                     ✓ OpenAI Codex",
            " Claude 5 Hour                   7 days",
            " ███████████████████  42% 2h14m  ██████████████████████   6% 3d",
            "",
            " ✓ Google AI Ultra",
            " Monthly allowance",
            " █████████████████████████   0%",
        ]
    );
    assert_eq!(
        meter_lines(providers(), 90),
        [
            " ✓ Anthropic                   ✓ OpenAI Codex                ✓ Google AI Ultra",
            " Claude 5 Hour                 7 days                        Monthly allowance",
            " █████████████████  42% 2h14m  ████████████████████   6% 3d  ███████████████████████   0%",
        ]
    );
}

#[test]
fn usage_cards_keep_each_account_of_a_provider_apart() {
    let lines = meter_lines(
        json!([
            {"card": "anthropic#0", "provider": "Anthropic", "account": "jo… · Max 20x",
             "label": "Claude 7 Day", "pct": 6.0},
            {"card": "anthropic#1", "provider": "Anthropic", "account": "ab… · Pro",
             "label": "Claude 7 Day", "pct": 55.0},
        ]),
        64,
    );
    assert_eq!(
        lines,
        [
            " ✓ Anthropic                     ✓ Anthropic",
            "   jo… · Max 20x                   ab… · Pro",
            " Claude 7 Day                    Claude 7 Day",
            " █████████████████████████   6%  █████████████████████████  55%",
        ]
    );
}

#[test]
fn usage_cards_flag_the_worst_limit_and_count_down_to_the_reset() {
    let card = |status: &str, pct: f64| {
        meter_lines(
            json!([{"provider": "xAI", "status": status, "label": "Monthly", "pct": pct}]),
            40,
        )[0]
        .clone()
    };
    assert_eq!(card("ok", 10.0), " ✓ xAI");
    assert_eq!(card("ok", 80.0), " ⚠ xAI");
    assert_eq!(card("warning", 10.0), " ⚠ xAI");
    assert_eq!(card("error", 10.0), " ✗ xAI");
    assert_eq!(card("ok", 100.0), " ✗ xAI");

    let countdown = |resets_at: Value| Dashboard::countdown(Some(&resets_at), NOW);
    assert_eq!(countdown(json!(NOW + 3 * 86_400_000)), "3d");
    assert_eq!(countdown(json!(NOW + 561_600_000)), "6d12h");
    assert_eq!(countdown(json!(NOW + 8_040_000)), "2h14m");
    assert_eq!(countdown(json!(NOW + 7_200_000)), "2h");
    assert_eq!(countdown(json!(NOW + 2_700_000)), "45m");
    assert_eq!(countdown(json!(NOW + 30_000)), "30s");
    assert_eq!(countdown(json!(NOW - 1_000)), "");
    assert_eq!(countdown(Value::Null), "");
    assert_eq!(Dashboard::countdown(None, NOW), "");
}

#[test]
fn an_unavailable_usage_card_shows_no_figure() {
    assert_eq!(
        meter_lines(
            json!([{"provider": "Antigravity", "status": "unavailable"}]),
            25
        ),
        [" – Antigravity", "   unavailable"]
    );
}

#[test]
fn meters_without_a_provider_keep_the_flat_claude_lines() {
    assert_eq!(
        meter_lines(json!([{"label": "Week all", "pct": 87}]), 60),
        [" Week all     ■■■■■■■■■■■■■■■■■■■■■■■■■■■  87%"]
    );
}

fn isolated(panels: &[&str]) -> Dashboard {
    let mut dash = master();
    dash.isolate(&panels.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>());
    dash
}

#[test]
fn each_master_pane_is_measured_and_draws_its_panels_bare_with_the_view_keys() {
    let overview = ["status", "version", "whats_new", "deploy", "usage"];
    assert_eq!(
        master().get_panes(80, 40),
        [overview.to_vec(), vec!["active"], vec!["done"]]
    );
    let group = isolated(&overview).measure_pane(80, NOW).unwrap();
    assert_eq!((group.label.as_str(), group.rows), ("Overview", Some(9)));
    let active = isolated(&["active"]).measure_pane(80, NOW).unwrap();
    assert_eq!((active.label.as_str(), active.rows), ("¹ active", Some(5)));
    assert_eq!(isolated(&["deploy"]).measure_pane(80, NOW), None);

    let mut dash = isolated(&["active"]);
    let screen = render(&mut dash, 80, 8);
    let lines: Vec<&str> = screen.lines().collect();
    assert!(lines[0].starts_with("     rexompTab"), "{screen}");
    assert!(
        !screen.contains('╭') && !screen.contains("demo"),
        "{screen}"
    );
    assert!(
        matches!(dash.key("i"), Some(Request::Run { .. })),
        "{screen}"
    );
}

#[test]
fn a_definition_problem_shows_in_the_corner_while_the_last_good_one_renders() {
    let mut dash = master();
    let broken = Definitions::load(&[
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        },
        LayerText {
            file: Some("/c/dashboard.toml".into()),
            text: "[panels.active]\nwidget = \"tabel\"\n".to_owned(),
        },
    ])
    .unwrap_err();
    dash.badge = Some(broken[0].to_string());
    let screen = render(&mut dash, 120, 20);
    assert!(
        screen
            .lines()
            .next()
            .unwrap()
            .contains("⚠ dashboard.toml:2: panels.active: unknown widget"),
        "{screen}"
    );
    assert!(!screen.contains("Restart"), "{screen}");
    assert!(screen.contains("fix-login"), "{screen}");
}

#[test]
fn a_config_for_a_newer_install_offers_a_restart_in_the_overview() {
    let mut dash = isolated(&["status", "version"]);
    dash.badge = Some("dashboard.toml:45: panels.actions: unknown field `zoom`".to_owned());
    dash.newer_install = Some("1.53.0".to_owned());
    let screen = render(&mut dash, 120, 18);
    let header = screen.lines().next().unwrap();
    assert!(header.contains("⚠ config needs rexomp v1.53.0"), "{screen}");
    assert!(!header.contains("unknown field"), "{screen}");
    let x = header
        .find("Restart")
        .map(|at| text::width(&header[..at]))
        .unwrap();
    let x = u16::try_from(x).unwrap();
    dash.press(x, 0);
    assert_eq!(
        dash.release(x, 0, NOW),
        Some(Request::Run {
            argv: vec!["rexomp".to_owned(), "restart".to_owned()],
            pane: false,
            zoom: false,
            label: None,
        })
    );
}

#[test]
fn a_config_for_a_newer_install_shows_no_restart_outside_the_overview() {
    let mut dash = isolated(&["active"]);
    dash.badge = Some("dashboard.toml:45: panels.actions: unknown field `zoom`".to_owned());
    dash.newer_install = Some("1.53.0".to_owned());
    let screen = render(&mut dash, 120, 18);
    let header = screen.lines().next().unwrap();
    assert!(header.contains("⚠ config needs rexomp v1.53.0"), "{screen}");
    assert!(!header.contains("Restart"), "{screen}");
    assert!(!header.contains("unknown field"), "{screen}");
}

#[test]
fn a_newer_version_offers_a_restart_in_the_overview() {
    let mut dash = isolated(&["status", "version"]);
    dash.set_data(
        "builtin:core.health",
        records(json!([{"online": true, "pending": 0, "banner": "", "held": 0, "version": "1.51.1", "latest": "1.52.0", "restart_waiting": null}])),
    );
    let screen = render(&mut dash, 120, 30);
    let (y, line) = screen
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("New rexomp version: v1.51.1 → "))
        .unwrap();
    let x = line
        .find("v1.52.0")
        .map(|at| text::width(&line[..at]))
        .unwrap();
    let (x, y) = (u16::try_from(x).unwrap(), u16::try_from(y).unwrap());
    dash.press(x, y);
    assert_eq!(
        dash.release(x, y, NOW),
        Some(Request::Run {
            argv: vec!["rexomp".to_owned(), "restart".to_owned()],
            pane: false,
            zoom: false,
            label: None,
        })
    );
}

#[test]
fn only_a_view_with_clock_dependent_text_needs_a_frame_each_second() {
    assert!(
        master().ticks(140, 40),
        "updated … ago and reset times move"
    );
    let mut work = work_pane();
    assert!(!work.ticks(100, 40));
    work.toast = Some(("done".to_owned(), NOW));
    assert!(!work.expire_toast(NOW - 1));
    assert!(work.expire_toast(NOW));
    assert!(work.toast.is_none());
}

#[test]
fn the_work_pane_reproduces_rexomp_0x() {
    let mut dash = work_pane();
    let screen = render(&mut dash, 80, 30);
    let lines: Vec<&str> = screen.lines().collect();
    assert_eq!(
        lines[0], "fix-login → origin/fix-login ↑2 ↓0 · ↓3 · PR #7 open · checks ✔",
        "{screen}"
    );
    // Buttons: the editor, Rebase (3 behind), Wrap, Delete, then pinned task 1.
    for label in ["Open in Zed e", "Rebase b", "Wrap w", "Delete d", "dev 1"] {
        assert!(
            lines[1..=6].iter().any(|l| l.contains(label)),
            "{label}\n{screen}"
        );
    }
    let work = lines.iter().position(|l| l.starts_with("Work ─")).unwrap();
    assert_eq!(text::width(lines[work]), 80, "{screen}");
    let body: Vec<&str> = lines[work + 1..29].iter().map(|l| l.trim_end()).collect();
    assert_eq!(
        body[..17],
        [
            "\u{f0a38} Task",
            " Fix the login redirect loop on expired sessions.",
            "",
            "\u{f0756} Progress 1/3",
            " ✔ Reproduce",
            " ▶ Fix the redirect",
            " ○ Report",
            "",
            "\u{f0718} Done · 2 commits · 3 files changed, 40 insertions(+), 2 deletions(-)",
            " acf5e3e fix(auth): keep the session",
            " 5b58c0e test(auth): expired sessions",
            "",
            "\u{f0cb6} In progress",
            " Working tree clean",
            "",
            "\u{f040d} Tasks █\u{f0e7}  search /█",
            " ▸ dev",
        ],
        "{screen}"
    );
    assert_eq!(
        lines[29], "←→ choose · ⏎ press · Tab next · / filter tasks · q quit",
        "{screen}"
    );
}

#[test]
fn an_in_place_work_pane_hides_the_branch_pr_rebase_review_and_done() {
    let mut dash = work_pane();
    let data = |value: Value| -> crate::data::SourceData { serde_json::from_value(value).unwrap() };
    dash.set_data(
        "builtin:rexomp_tab.task",
        data(json!({"items": [{"line": "Reword the onboarding emails."}],
            "meta": {"kind": "[Chore]", "title": "Copy tweaks", "branch": "", "slug": "copy-tweaks",
                "block": "block:w", "worktree": "/w/app", "base": "", "in_place": true,
                "editor_label": "Open in Zed", "editor_kind": "editor", "review_kind": "review", "editor_ready": true}})),
    );
    dash.set_data("builtin:rexomp_tab.upstream", data(json!({})));
    dash.set_data(
        "builtin:rexomp_tab.pr",
        data(json!({"meta": {"checked": false}})),
    );
    dash.set_data(
        "builtin:git.commits",
        data(json!({"meta": {"in_place": true}})),
    );
    dash.set_data(
        "builtin:git.status",
        data(json!({"items": [{"kind": "heading", "text": " Not staged"},
            {"kind": "unstaged", "text": "   M emails.md", "path": "emails.md", "file": "/w/app/emails.md"}]})),
    );
    let screen = render(&mut dash, 100, 30);
    let lines: Vec<&str> = screen.lines().collect();
    assert_eq!(lines[0].trim(), "", "{screen}");
    for label in [
        "Open in Zed e",
        "Wrap w",
        "Delete d",
        "dev 1",
        "In progress",
        "M emails.md",
    ] {
        assert!(screen.contains(label), "{label}\n{screen}");
    }
    for label in [
        "Create PR",
        "Address review",
        "Rebase",
        "Review",
        "Done ·",
        "upstream",
        "PR #",
    ] {
        assert!(!screen.contains(label), "{label}\n{screen}");
    }
}

#[test]
fn the_tasks_section_shows_ten_rows_and_the_selection_scrolls_to_the_others() {
    let mut dash = work_pane();
    let tasks = |count: usize| {
        records(Value::Array(
            (1..=count)
                .map(|n| json!({"label": format!("task{n:02}"), "command": "true"}))
                .collect(),
        ))
    };
    dash.set_data("builtin:rexomp_tab.tasks", tasks(11));
    let screen = render(&mut dash, 80, 50);
    let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
    let tenth = lines.iter().position(|l| *l == " ▸ task10").unwrap();
    assert_eq!(lines[tenth + 1], "   … 1 more", "{screen}");
    dash.set_data("builtin:rexomp_tab.tasks", tasks(12));
    let screen = render(&mut dash, 80, 50);
    let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
    let tenth = lines.iter().position(|l| *l == " ▸ task10").unwrap();
    assert_eq!(lines[tenth + 1], "   … 2 more", "{screen}");
    assert!(!screen.contains("task11"), "{screen}");
    dash.key("Tab");
    render(&mut dash, 80, 50);
    for _ in 0..10 {
        dash.key("Down");
    }
    let screen = render(&mut dash, 80, 50);
    let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
    let second = lines.iter().position(|l| *l == " ▸ task02").unwrap();
    let shown: Vec<String> = (2..=11).map(|n| format!(" ▸ task{n:02}")).collect();
    assert_eq!(lines[second - 1], "   … 1 more", "{screen}");
    assert_eq!(lines[second..second + 10], shown, "{screen}");
    assert_eq!(lines[second + 10], "   … 1 more", "{screen}");
    assert_eq!(
        dash.key("Enter"),
        Some(Request::Run {
            argv: ["sh", "-c", "true"].map(String::from).to_vec(),
            pane: true,
            zoom: false,
            label: Some("task11".to_owned()),
        })
    );
}

#[test]
fn the_done_section_shows_the_latest_ten_commits() {
    let mut dash = work_pane();
    let commits: Vec<Value> = (1..=12)
        .map(|n| json!({"hash": format!("c{n:02}"), "subject": format!("commit {n:02}"), "pushed": false}))
        .collect();
    dash.set_data(
        "builtin:git.commits",
        serde_json::from_value(json!({"items": commits, "meta": {"count": 12}})).unwrap(),
    );
    let screen = render(&mut dash, 80, 50);
    let lines: Vec<&str> = screen.lines().map(str::trim_end).collect();
    assert!(screen.contains("Done · 12 commits"), "{screen}");
    let tenth = lines
        .iter()
        .position(|l| l.contains("c10 commit 10"))
        .unwrap();
    assert_eq!(lines[tenth + 1], "   … 2 more", "{screen}");
    assert!(!screen.contains("c11"), "{screen}");
}

#[test]
fn a_parent_lists_its_children_above_the_work_and_c_digits_jump_without_taking_the_pins() {
    let mut dash = work_pane();
    dash.set_data(
        "builtin:rexomp_tab.children",
        records(json!([
            {"slug": "login-cookie", "name": "[Fix] Login cookie", "branch": "fix/login-cookie", "pr": "#8",
             "pr_state": "OPEN", "status": "working", "dot": "●", "report": "PR #8 opened",
             "tab": "open", "rexomp_tab": "session:s|window:5", "created_at": 1},
            {"slug": "login-copy", "name": "[Fix] Login copy", "branch": "fix/login-copy", "pr": null,
             "pr_state": null, "status": "wrapped", "dot": "●", "report": null,
             "tab": "closed", "rexomp_tab": "session:s|", "created_at": 2},
        ])),
    );
    let screen = render(&mut dash, 100, 34);
    let lines: Vec<&str> = screen.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.starts_with("Children · c1-c9 jump ─"))
        .unwrap();
    assert_eq!(
        lines[at + 1..=at + 3]
            .iter()
            .map(|l| l.trim_end())
            .collect::<Vec<_>>(),
        [
            "      child              branch           pr  state status  last report",
            " c1 ● [Fix] Login cookie fix/login-cookie #8  open  working PR #8 opened",
            "    ● [Fix] Login copy   fix/login-copy       -     wrapped",
        ],
        "{screen}"
    );
    assert_eq!(lines[at + 4].trim_end(), "", "{screen}");
    assert!(lines[at + 5].contains("PR #7 p█ ·"), "{screen}");
    assert_eq!(lines[at + 6].trim_end(), "", "{screen}");
    assert!(lines[at + 7].starts_with("Work ─"), "{screen}");
    assert_eq!(dash.key("c"), None);
    assert_eq!(
        dash.key("1"),
        Some(Request::Jump("session:s|window:5".to_owned()))
    );
    // A wrapped child has no tab: no key, and the pinned task keeps 1.
    assert_eq!(dash.key("c"), None);
    assert_eq!(dash.key("2"), None);
    assert!(matches!(dash.key("1"), Some(Request::Run { .. })));
    let narrow = render(&mut dash, 50, 34);
    assert!(narrow.contains(" c1 ● [Fix] Login cookie"), "{narrow}");

    dash.set_data("builtin:rexomp_tab.children", records(json!([])));
    let screen = render(&mut dash, 100, 34);
    assert!(!screen.contains("Children"), "{screen}");
}

#[test]
fn a_task_with_an_issue_shows_open_ticket() {
    let mut dash = work_pane();
    render(&mut dash, 80, 30);
    assert_eq!(dash.key("o"), None);
    dash.set_data(
        "builtin:rexomp_tab.task",
        serde_json::from_value(json!({"items": [{"line": "Keep the cookie."}],
            "meta": {"kind": "[Fix]", "title": "Login cookie", "branch": "fix/login-cookie", "slug": "login-cookie",
                "block": "block:c", "worktree": "/w/login-cookie", "base": "origin/main",
                "editor_label": "Open in Zed", "editor_kind": "editor", "review_kind": "review", "editor_ready": true,
                "issue_url": "https://github.com/o/r/issues/3"}}))
        .unwrap(),
    );
    let screen = render(&mut dash, 100, 30);
    assert!(screen.contains("Open ticket o"), "{screen}");
    assert_eq!(
        dash.key("o"),
        Some(Request::OpenUrl(
            "https://github.com/o/r/issues/3".to_owned()
        ))
    );
}

#[test]
fn the_master_keeps_a_child_right_after_its_parent_as_the_source_orders_them() {
    let mut dash = master();
    dash.set_data(
        "builtin:rexomp_tabs.active",
        records(json!([
            {"slug": "add-export", "name": "add-export", "status": "working", "group": "Working", "dot": "●",
             "tab": "open", "age": 60, "rexomp_tab": "session:s|window:2", "created_at": 2},
            {"slug": "export-csv", "name": "↳ export-csv", "parent": "add-export", "status": "idle",
             "group": "Working", "dot": "●", "tab": "open", "age": 30, "rexomp_tab": "session:s|window:3",
             "created_at": 3},
            {"slug": "fix-login", "name": "fix-login", "status": "working", "group": "Working", "dot": "●",
             "tab": "open", "age": 90, "rexomp_tab": "session:s|window:1", "created_at": 1},
        ])),
    );
    let screen = render(&mut dash, 80, 22);
    let names: Vec<&str> = screen
        .lines()
        .filter_map(|l| l.split('●').nth(1))
        .map(|rest| rest.split_whitespace().next().unwrap_or_default())
        .take(3)
        .collect();
    assert!(screen.contains("2 ● ↳ export-csv"), "{screen}");
    assert_eq!(names, ["add-export", "↳", "fix-login"], "{screen}");
}

#[test]
fn table_columns_drop_by_order_before_the_name_falls_under_its_protection() {
    let mut dash = master();
    let narrow = render(&mut dash, 40, 30);
    let row = narrow.lines().find(|l| l.contains("fix-login")).unwrap();
    // Model (drop 1) and tab (drop 2) went; the name is whole.
    assert!(!row.contains("opus"), "{narrow}");
    assert!(!row.contains("open   open"), "{narrow}");
    assert!(row.contains("fix-login"), "{narrow}");
}

#[test]
fn without_an_editor_the_button_opens_the_settings() {
    let mut dash = work_pane();
    let mut task = dash.data("builtin:rexomp_tab.task").cloned().unwrap();
    task.meta
        .insert("editor_label".to_owned(), json!("Set editor.command"));
    task.meta.insert("editor_ready".to_owned(), json!(false));
    dash.set_data("builtin:rexomp_tab.task", task);
    let screen = render(&mut dash, 80, 30);
    assert!(screen.contains("Set editor.command e"), "{screen}");
    assert_eq!(
        dash.key("e"),
        Some(Request::Run {
            argv: [
                "rexomp", "onboard", "--pane", "--step", "settings", "--zoom"
            ]
            .map(String::from)
            .to_vec(),
            pane: false,
            zoom: false,
            label: None,
        })
    );
}

#[test]
fn reinit_shows_only_when_the_init_failed_and_runs_rexomp_reinit() {
    let mut dash = work_pane();
    let screen = render(&mut dash, 80, 30);
    assert!(!screen.contains("Reinit"), "{screen}");
    assert_eq!(dash.key("i"), None);
    assert!(dash.confirm.is_none());
    let mut task = dash.data("builtin:rexomp_tab.task").cloned().unwrap();
    task.meta.insert("init_failed".to_owned(), json!(true));
    dash.set_data("builtin:rexomp_tab.task", task);
    let screen = render(&mut dash, 80, 30);
    assert!(screen.contains("Reinit i"), "{screen}");
    assert_eq!(dash.key("i"), None, "Reinit asks first");
    assert_eq!(
        dash.key("y"),
        Some(Request::Run {
            argv: ["rexomp", "reinit", "fix-login"].map(String::from).to_vec(),
            pane: false,
            zoom: false,
            label: None,
        })
    );
}

#[test]
fn a_rexomp_tab_being_removed_says_so_and_ignores_actions() {
    let mut dash = master();
    dash.set_data(
        "builtin:rexomp_tabs.active",
        records(json!([
            {"slug": "old", "name": "old", "status": "removing", "group": "Removing", "dot": "●",
             "tab": "open", "age": 60, "activity": "removing…", "rexomp_tab": "session:s|window:9", "created_at": 1},
        ])),
    );
    let screen = render(&mut dash, 80, 22);
    assert!(screen.contains("removing…"), "{screen}");
    assert_eq!(dash.key("1"), None);
    assert_eq!(dash.click(10, 5, NOW), None);
}

#[test]
fn the_empty_text_wraps_over_the_panel_rows_and_is_cut_when_they_run_out() {
    let screen = |max: &str| {
        let layer = LayerText {
            file: None,
            text: format!(
                r#"
[panels.tickets]
widget = "table"
source = "command:tickets"
columns = [{{ field = "title" }}]
empty = "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima"
height = {{ min = 1, max = {max} }}

[sources.tickets]
command = ["true"]

[[views.master.layouts]]
when = "true"
root = {{ col = ["tickets"] }}
"#
            ),
        };
        let def = Definitions::load(&[
            LayerText {
                file: None,
                text: DEFAULT.to_owned(),
            },
            layer,
        ])
        .unwrap();
        let mut dash = Dashboard::new(def, "master", "demo");
        dash.set_data("command:tickets", records(json!([])));
        render(&mut dash, 30, 12)
    };
    let tall = screen("\"rows\"");
    assert!(tall.contains("   alpha bravo charlie delta"), "{tall}");
    assert!(tall.contains("   india juliet kilo lima"), "{tall}");
    assert!(!tall.contains('…'), "{tall}");
    let short = screen("3");
    assert!(short.contains("   alpha bravo charlie delta"), "{short}");
    assert!(short.contains("   echo foxtrot golf hotel …"), "{short}");
    assert!(!short.contains("lima"), "{short}");
}

#[test]
fn a_rows_capped_panel_keeps_all_its_rows_above_its_button_bar() {
    let layer = LayerText {
        file: None,
        text: r#"
[panels.tickets]
widget = "table"
source = "command:tickets"
columns = [{ field = "title" }]
height = { min = 3, max = "rows+0" }
buttons = [{ key = "r", label = "Refresh", action = "refresh" }]

[sources.tickets]
command = ["true"]

[[views.master.layouts]]
when = "true"
root = { col = ["tickets"] }
"#
        .to_owned(),
    };
    let def = Definitions::load(&[
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        },
        layer,
    ])
    .unwrap();
    let mut dash = Dashboard::new(def, "master", "demo");
    dash.set_data(
        "command:tickets",
        records(json!([{"title": "alpha"}, {"title": "bravo"}, {"title": "charlie"}])),
    );
    let screen = render(&mut dash, 40, 20);
    for title in ["alpha", "bravo", "charlie", "Refresh"] {
        assert!(screen.contains(title), "{screen}");
    }
}
