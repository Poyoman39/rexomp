use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use serde_json::{Value, json};

use super::{Dashboard, Request};
use crate::button::Compact;
use crate::data::SourceData;
use crate::def::{DEFAULT, Definitions, LayerText};
use crate::text::{self, plain};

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
            {"label": "Session 5h", "pct": 42, "resets_at": NOW + 3_600_000},
            {"label": "Week all", "pct": 87},
        ],
        "meta": {"account": "jo… · max · 1 reset available"},
        "fetched_at": NOW - 120_000,
    }))
    .unwrap();
    usage.stale = false;
    dash.set_data("plugin:usage/claude", usage);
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
        [lines[14], lines[16], lines[17]],
        [
            "│ jo… · max · 1 reset available                                                │",
            "│ Week all     ■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■  87%              │",
            "╰─ updated 2m ago · c refresh ─────────────────────────────────────────────────╯",
        ],
        "{narrow}"
    );
    // The reset time is local, so only its place is pinned.
    assert!(
        lines[15]
            .starts_with("│ Session 5h   ■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■  42% ↻ ")
            && lines[15].ends_with("      │"),
        "{narrow}"
    );
    for line in &lines[2..=17] {
        assert_eq!(text::width(line), 80, "{line:?}");
    }
    // No deploy.sh: its panel is hidden.
    assert!(!narrow.contains("next deploy"), "{narrow}");

    // Wide: the status line tops the left column, claude is the right column, and the jump hint
    // goes to the last left panel.
    let wide = render(&mut dash, 140, 14);
    let lines: Vec<&str> = wide.lines().collect();
    assert!(lines[0].starts_with(" demo"), "{wide}");
    assert!(lines[1].starts_with(" Rexomp: v1.29.0"), "{wide}");
    assert!(lines[2].starts_with("╭─¹ active ─"), "{wide}");
    let claude_at = lines[0].find("╭─³ claude").unwrap();
    // eclips: claude takes 38% of 140 = 53 columns.
    assert_eq!(text::width(&lines[0][..claude_at]), 87, "{wide}");
    assert!(lines[0].ends_with('╮'), "{wide}");
    assert_eq!(text::width(lines[0]), 140, "{wide}");
    assert!(lines[12].starts_with("╰─ ¹⁻⁹ jump ─"), "{wide}");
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
    assert_eq!((group.label.as_str(), group.rows), ("Overview", Some(7)));
    let active = isolated(&["active"]).measure_pane(80, NOW).unwrap();
    assert_eq!((active.label.as_str(), active.rows), ("¹ active", None));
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
fn keys_jump_and_clicks_hit_rows_and_d_needs_a_digit() {
    let mut dash = master();
    render(&mut dash, 80, 22);
    assert_eq!(
        dash.key("1"),
        Some(Request::Jump("session:s|window:1".to_owned()))
    );
    // A done rexompTab's tab is closed: its row has no jump.
    assert_eq!(dash.key("3"), None);
    assert_eq!(dash.key("9"), None);
    assert_eq!(dash.click(10, 7, NOW), None);
    assert_eq!(
        dash.click(10, 7, NOW + 100),
        Some(Request::Jump("session:s|window:2".to_owned()))
    );
    assert_eq!(
        dash.key("c"),
        Some(Request::Refresh(vec!["plugin:usage/claude".to_owned()]))
    );
    assert_eq!(dash.key("e"), Some(Request::EditDashboard));
    assert_eq!(dash.key("?"), None);
    assert!(dash.help);

    dash.set_data(
        "builtin:rexomp_tabs.active",
        records(json!([
            {"slug": "fix-login", "name": "fix-login", "status": "idle", "group": "No tab", "dot": "●",
             "tab": "closed", "age": 754, "rexomp_tab": "session:s|window:1", "created_at": 1},
        ])),
    );
    dash.help = false;
    render(&mut dash, 80, 22);
    assert_eq!(dash.key("1"), None);
}

#[test]
fn a_click_selects_a_row_and_a_double_click_on_it_runs_its_action() {
    let mut dash = master();
    render(&mut dash, 80, 22);
    let second = Some(Request::Jump("session:s|window:2".to_owned()));
    dash.press(10, 7);
    assert_eq!(dash.release(10, 7, NOW), None, "one click only selects");
    render(&mut dash, 80, 22);
    assert_eq!(dash.key("Enter"), second);
    dash.press(10, 7);
    assert_eq!(dash.release(10, 7, NOW + super::DOUBLE_CLICK_MS), None);
    dash.press(10, 5);
    assert_eq!(
        dash.release(10, 5, NOW + super::DOUBLE_CLICK_MS + 100),
        None
    );
    dash.press(10, 7);
    assert_eq!(dash.release(10, 7, NOW + 2000), None);
    dash.press(10, 7);
    assert_eq!(dash.release(10, 7, NOW + 2100), second);
    dash.key("Up");
    assert_eq!(
        dash.key("Enter"),
        Some(Request::Jump("session:s|window:1".to_owned()))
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
    let screen = render(&mut dash, 120, 18);
    assert!(
        screen
            .lines()
            .next()
            .unwrap()
            .contains("⚠ dashboard.toml:2: panels.active: unknown widget"),
        "{screen}"
    );
    assert!(screen.contains("fix-login"), "{screen}");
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
        data(json!({"items": [{"line": "acf5e3e fix(auth): keep the session"}, {"line": "5b58c0e test(auth): expired sessions"}],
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
    // Buttons: the editor, Open PR, Rebase (3 behind), Wrap, Delete, then pinned task 1.
    for label in [
        "Open in Zed e",
        "Open PR p",
        "Rebase b",
        "Wrap w",
        "Delete d",
        "dev 1",
    ] {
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
fn the_work_pane_keys_buttons_rows_filter_and_quit() {
    let mut dash = work_pane();
    render(&mut dash, 80, 30);
    // No button has the focus until a key moves it; ←→ choose, Enter presses.
    assert_eq!(dash.key("Enter"), None);
    assert_eq!(dash.key("Right"), None);
    assert_eq!(
        dash.key("Enter"),
        Some(Request::OpenEditor("/w/fix-login".to_owned()))
    );
    assert_eq!(dash.key("Right"), None);
    assert_eq!(
        dash.key("Enter"),
        Some(Request::OpenUrl("https://github.com/o/r/pull/7".to_owned()))
    );
    assert_eq!(dash.key("b"), None, "Rebase asks first");
    assert!(
        dash.confirm
            .as_ref()
            .unwrap()
            .question
            .contains("3 commits behind")
    );
    assert_eq!(
        dash.key("y"),
        Some(Request::SendToAgent {
            block: "block:w".to_owned(),
            text: "Rebase this branch on origin/main and resolve any conflicts.".to_owned()
        })
    );
    // Tab moves to the rows: the tasks run in a service pane named after them.
    assert_eq!(dash.key("Tab"), None);
    render(&mut dash, 80, 30);
    let run = |label: &str, command: &str| Request::Run {
        argv: ["sh", "-c", command].map(String::from).to_vec(),
        pane: true,
        label: Some(label.to_owned()),
    };
    assert_eq!(dash.key("Down"), None);
    assert_eq!(dash.key("Enter"), Some(run("test", "npm test")));
    assert_eq!(dash.key("1"), Some(run("dev", "npm run dev")));
    // `/` filters the tasks.
    assert_eq!(dash.key("/"), None);
    for c in ["x", "y"] {
        dash.key(c);
    }
    let screen = render(&mut dash, 80, 30);
    assert!(
        screen
            .lines()
            .any(|l| l.contains("Tasks") && l.contains("xy▏")),
        "{screen}"
    );
    assert!(screen.contains(" No task matches"), "{screen}");
    assert!(screen.contains("type to filter: xy"), "{screen}");
    dash.key("Esc");
    let screen = render(&mut dash, 80, 30);
    assert!(screen.contains(" ▸ test"), "{screen}");
    assert_eq!(dash.key("q"), Some(Request::Quit));
}

#[test]
fn the_tasks_filter_matches_a_substring_and_keeps_the_running_tasks() {
    let mut dash = work_pane();
    dash.set_data(
        "builtin:rexomp_tab.tasks",
        records(json!([
            {"label": "build", "command": "make", "state": "running", "status": "running"},
            {"label": "check:vitest:all", "command": "vitest"},
            {"label": "lint", "command": "eslint"},
        ])),
    );
    dash.key("/");
    for c in ["V", "i", "t", "e", "s", "t"] {
        dash.key(c);
    }
    let screen = render(&mut dash, 80, 30);
    assert!(
        screen
            .lines()
            .any(|l| l.contains("Tasks") && l.contains("Vitest▏")),
        "{screen}"
    );
    assert!(screen.contains(" ▸ check:vitest:all"), "{screen}");
    assert!(screen.contains(" ▸ build  running"), "{screen}");
    assert!(!screen.contains(" ▸ lint"), "{screen}");
    dash.key("Esc");
    dash.key("/");
    for c in ["c", "v", "a"] {
        dash.key(c);
    }
    let screen = render(&mut dash, 80, 30);
    assert!(!screen.contains(" ▸ check:vitest:all"), "{screen}");
    assert!(screen.contains(" ▸ build  running"), "{screen}");
}

#[test]
fn clicking_the_tasks_search_button_starts_the_filter() {
    let mut dash = work_pane();
    let screen = render(&mut dash, 80, 30);
    let lines: Vec<&str> = screen.lines().collect();
    let row = lines.iter().position(|l| l.contains("Tasks")).unwrap();
    let x = lines[row]
        .find("search")
        .map(|b| lines[row][..b].chars().count())
        .unwrap() as u16;
    dash.press(x, row as u16);
    assert_eq!(dash.release(x, row as u16, NOW), None);
    dash.key("d");
    let screen = render(&mut dash, 80, 30);
    assert!(
        screen
            .lines()
            .any(|l| l.contains("Tasks") && l.contains("d▏")),
        "{screen}"
    );
    assert!(screen.contains("type to filter: d"), "{screen}");
    dash.key("Enter");
    dash.press(x, row as u16);
    assert_eq!(dash.release(x, row as u16, NOW), None);
    dash.key("e");
    let screen = render(&mut dash, 80, 30);
    assert!(screen.contains("type to filter: de"), "{screen}");
}

#[test]
fn the_tasks_heading_shows_the_filter_field_instead_of_the_search_button_until_esc() {
    let mut dash = work_pane();
    let heading = |dash: &mut Dashboard| {
        render(dash, 80, 30)
            .lines()
            .find(|l| l.contains("Tasks"))
            .unwrap()
            .to_owned()
    };
    assert!(heading(&mut dash).contains("search"));
    dash.key("/");
    dash.key("d");
    let line = heading(&mut dash);
    assert!(line.contains("d▏") && !line.contains("search"), "{line}");
    dash.key("Enter");
    let line = heading(&mut dash);
    assert!(
        line.contains(" d ") && !line.contains("▏") && !line.contains("search"),
        "{line}"
    );
    dash.key("Esc");
    let line = heading(&mut dash);
    assert!(line.contains("search") && !line.contains(" d "), "{line}");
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
            label: Some("task11".to_owned()),
        })
    );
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
    assert!(lines[at + 5].starts_with("Work ─"), "{screen}");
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
fn the_work_pane_buttons_take_the_style_and_their_whole_box_is_the_hit_box() {
    let mut dash = work_pane();
    dash.look.compact = Compact::Never;
    let wrap = Request::SendToAgent {
        block: "block:w".to_owned(),
        text: "/rx-wrap".to_owned(),
    };
    let screen = render(&mut dash, 80, 30);
    let lines: Vec<&str> = screen.lines().collect();
    let row = lines.iter().position(|l| l.contains("Wrap w")).unwrap() as u16;
    let x = lines[row as usize]
        .find("Wrap")
        .map(|b| lines[row as usize][..b].chars().count())
        .unwrap() as u16;
    // The top edge of the pill is part of the button; Wrap asks first.
    dash.press(x, row - 1);
    assert_eq!(dash.release(x, row - 1, NOW), None);
    assert_eq!(
        dash.confirm.as_ref().unwrap().question,
        "Wrap this rexompTab? (/rx-wrap)"
    );
    assert_eq!(dash.key("y"), Some(wrap.clone()));
    dash.press(x, row);
    assert_eq!(
        dash.release(79, row, NOW),
        None,
        "down on one button, up on another"
    );
    dash.hover = Some((x, row));
    let mut hovered = Buffer::empty(Rect::new(0, 0, 80, 30));
    dash.render(hovered.area, &mut hovered, NOW);
    dash.hover = None;
    let mut still = Buffer::empty(Rect::new(0, 0, 80, 30));
    dash.render(still.area, &mut still, NOW);
    assert_eq!(plain(&hovered), plain(&still));
    assert_ne!(hovered, still);
    // Delete is a wrap with the result forced: `n` or Esc sends nothing, `y` sends it.
    for no in ["n", "Esc"] {
        assert_eq!(dash.key("d"), None);
        assert_eq!(
            dash.confirm.as_ref().unwrap().question,
            "Wrap this rexompTab as cancelled?"
        );
        assert_eq!(dash.key(no), None);
        assert!(dash.confirm.is_none());
    }
    assert_eq!(dash.key("w"), None);
    assert_eq!(dash.key("y"), Some(wrap));
    assert_eq!(dash.key("d"), None);
    assert_eq!(
        dash.key("y"),
        Some(Request::SendToAgent {
            block: "block:w".to_owned(),
            text: "/rx-wrap cancelled".to_owned(),
        })
    );
}

#[test]
fn table_columns_drop_by_order_before_the_name_falls_under_its_protection() {
    let mut dash = master();
    let narrow = render(&mut dash, 40, 17);
    let row = narrow.lines().find(|l| l.contains("fix-login")).unwrap();
    // Model (drop 1) and tab (drop 2) went; the name is whole.
    assert!(!row.contains("opus"), "{narrow}");
    assert!(!row.contains("open   open"), "{narrow}");
    assert!(row.contains("fix-login"), "{narrow}");
}

#[test]
fn without_an_editor_the_button_says_how_to_set_one_and_stays_off() {
    let mut dash = work_pane();
    let mut task = dash.data("builtin:rexomp_tab.task").cloned().unwrap();
    task.meta
        .insert("editor_label".to_owned(), json!("Set editor.command"));
    task.meta.insert("editor_ready".to_owned(), json!(false));
    dash.set_data("builtin:rexomp_tab.task", task);
    let screen = render(&mut dash, 80, 30);
    assert!(screen.contains("Set editor.command e"), "{screen}");
    assert_eq!(dash.key("e"), None);
    // → focuses the first button that works.
    assert_eq!(dash.key("Right"), None);
    assert_eq!(
        dash.key("Enter"),
        Some(Request::OpenUrl("https://github.com/o/r/pull/7".to_owned()))
    );
}

#[test]
fn nothing_is_selected_until_a_key_or_click_and_esc_clears_the_selection() {
    let draw = |dash: &mut Dashboard| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 30));
        dash.render(buf.area, &mut buf, NOW);
        buf
    };
    let mut dash = work_pane();
    let fresh = draw(&mut dash);
    assert_eq!(dash.key("Right"), None);
    assert_ne!(draw(&mut dash), fresh, "→ selects the first button");
    assert_eq!(dash.key("Esc"), None);
    assert_eq!(draw(&mut dash), fresh, "Esc leaves nothing selected");
    assert_eq!(dash.key("Enter"), None);
    assert_eq!(dash.key("Left"), None);
    assert_eq!(
        dash.key("Enter"),
        Some(Request::Run {
            argv: ["sh", "-c", "npm run dev"].map(String::from).to_vec(),
            pane: true,
            label: Some("dev".to_owned()),
        }),
        "← from nothing selects the last button"
    );

    let mut dash = master();
    let fresh = draw(&mut dash);
    dash.press(10, 7);
    assert_eq!(dash.release(10, 7, NOW), None);
    assert_ne!(draw(&mut dash), fresh, "the clicked row is highlighted");
    assert_eq!(dash.key("Esc"), None);
    assert_eq!(draw(&mut dash), fresh, "Esc leaves no row highlighted");
    assert_eq!(dash.key("Enter"), None);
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
            label: None,
        })
    );
}

#[test]
fn the_selected_row_is_tinted_and_bold_keeping_its_colors_and_bold_only_when_unfocused() {
    use ratatui::style::{Color, Modifier};
    let mut dash = work_pane();
    render(&mut dash, 80, 30);
    let cell_of = |dash: &mut Dashboard, text: &str| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 80, 30));
        dash.render(buf.area, &mut buf, NOW);
        let screen = plain(&buf);
        let y = screen.lines().position(|l| l.contains(text)).unwrap() as u16;
        let x = screen
            .lines()
            .nth(y as usize)
            .unwrap()
            .find('▸')
            .map(|b| screen.lines().nth(y as usize).unwrap()[..b].chars().count())
            .unwrap() as u16;
        buf[(x + 2, y)].clone()
    };
    assert_eq!(dash.key("Tab"), None);
    let focused = cell_of(&mut dash, "▸ dev");
    assert_eq!(focused.bg, Color::Rgb(40, 44, 56));
    assert!(focused.modifier.contains(Modifier::BOLD));
    assert!(!focused.modifier.contains(Modifier::REVERSED));
    let other = cell_of(&mut dash, "▸ test");
    assert_eq!(other.bg, Color::Reset);
    // Back on the buttons: the row stays selected, bold only.
    assert_eq!(dash.key("Tab"), None);
    let unfocused = cell_of(&mut dash, "▸ dev");
    assert_eq!(unfocused.bg, Color::Reset);
    assert!(unfocused.modifier.contains(Modifier::BOLD));
}

#[test]
fn a_definition_can_restyle_the_selection() {
    use ratatui::style::{Color, Modifier};
    let def = Definitions::load(&[
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        },
        LayerText {
            file: None,
            text: "[styles]\nselected = \"reverse\"\n".to_owned(),
        },
    ])
    .unwrap();
    assert_eq!(def.styles["selected"], "reverse");
    assert_eq!(def.styles["selected_inactive"], "bold");
    let broken = Definitions::load(&[
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        },
        LayerText {
            file: None,
            text: "[styles]\nselected = \"bg:#zz0000\"\n".to_owned(),
        },
    ])
    .unwrap_err();
    assert!(
        broken[0]
            .to_string()
            .contains("styles.selected: unknown style \"bg:#zz0000\""),
        "{broken:?}"
    );
    let style = crate::theme::Theme::get("bold bg:#282c38 #ff0000");
    assert_eq!(style.bg, Some(Color::Rgb(40, 44, 56)));
    assert_eq!(style.fg, Some(Color::Rgb(255, 0, 0)));
    assert!(style.add_modifier.contains(Modifier::BOLD));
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
fn a_row_button_acts_on_the_focused_row_and_is_inactive_without_one() {
    let tickets = LayerText {
        file: None,
        text: r#"
[panels.tickets]
widget = "table"
source = "command:tickets"
row_action = { action = "open_url", target = "{url}" }
columns = [{ field = "title" }]
buttons = [{ key = "o", label = "Open", row = true, action = "open_url", target = "{url}", when = "url != null" }]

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
        tickets,
    ])
    .unwrap();
    let mut dash = Dashboard::new(def, "master", "demo");
    dash.set_data(
        "command:tickets",
        records(json!([
            {"title": "first", "url": "https://a"},
            {"title": "second", "url": "https://b"},
            {"title": "third"},
        ])),
    );
    render(&mut dash, 60, 14);
    assert_eq!(dash.key("o"), None);
    dash.key("Tab");
    dash.key("Down");
    render(&mut dash, 60, 14);
    assert_eq!(
        dash.key("o"),
        Some(Request::OpenUrl("https://b".to_owned()))
    );
    dash.key("Down");
    render(&mut dash, 60, 14);
    assert_eq!(dash.key("o"), None);
}

#[test]
fn a_refresh_button_row_action_or_view_key_refreshes_its_source() {
    let tickets = LayerText {
        file: None,
        text: r#"
[panels.tickets]
widget = "table"
source = "command:tickets"
row_action = { action = "refresh" }
row_keys = "digits"
columns = [{ field = "title" }]
buttons = [{ key = "r", label = "Refresh", action = "refresh" }]

[sources.tickets]
command = ["true"]

[views.master]
keys = { R = { action = "refresh" } }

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
        tickets,
    ])
    .unwrap();
    let mut dash = Dashboard::new(def, "master", "demo");
    dash.set_data("command:tickets", records(json!([{"title": "first"}])));
    render(&mut dash, 60, 14);
    let tickets = Some(Request::Refresh(vec!["command:tickets".to_owned()]));
    assert_eq!(dash.key("r"), tickets);
    assert_eq!(dash.key("1"), tickets);
    assert_eq!(dash.key("R"), Some(Request::Refresh(Vec::new())));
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
fn the_buttons_stay_at_the_panel_bottom_when_a_row_button_is_hidden() {
    let tickets = LayerText {
        file: None,
        text: r#"
[panels.tickets]
widget = "table"
source = "command:tickets"
columns = [{ field = "title" }]
buttons = [
  { key = "o", label = "Open the selected ticket url", row = true, action = "open_url", target = "{url}", when = "url != null" },
  { key = "n", label = "New ticket from scratch here", action = "open_url", target = "https://n" },
]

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
        tickets,
    ])
    .unwrap();
    let mut dash = Dashboard::new(def, "master", "demo");
    dash.look.compact = Compact::Never;
    dash.set_data("command:tickets", records(json!([{"title": "first"}])));
    let screen = render(&mut dash, 60, 14);
    let lines: Vec<&str> = screen.lines().collect();
    assert!(!screen.contains("Open the selected"), "{screen}");
    assert!(lines[6].starts_with("│ ▗"), "{screen}");
    assert!(
        lines[7].contains("New ticket from scratch here"),
        "{screen}"
    );
    assert!(lines[8].starts_with("│ ▝"), "{screen}");
    assert!(lines[9].trim_matches('│').trim().is_empty(), "{screen}");
    assert!(lines[10].starts_with('╰'), "{screen}");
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

fn locate_column(line: &str, text: &str) -> u16 {
    line[..line.find(text).unwrap()].chars().count() as u16
}

#[test]
fn a_clicked_table_row_is_tinted_and_bold_and_each_column_keeps_its_color() {
    use ratatui::style::{Color, Modifier};
    let mut dash = build_colored_worktrees();
    let (y, line) = find_row(&render(&mut dash, 60, 10), "feat/two");
    assert_eq!(dash.click(10, y, NOW), None);
    let mut buf = Buffer::empty(Rect::new(0, 0, 60, 10));
    dash.render(buf.area, &mut buf, NOW);
    let column_of = |text: &str| locate_column(&line, text);
    let inner: Vec<_> = (1..59).map(|x| buf[(x, y)].clone()).collect();
    assert!(inner.iter().all(|cell| cell.bg == Color::Rgb(40, 44, 56)
        && cell.modifier.contains(Modifier::BOLD)
        && !cell.modifier.contains(Modifier::REVERSED)));
    assert_eq!(buf[(column_of("feat/two"), y)].fg, Color::LightGreen);
    assert_eq!(buf[(column_of("3.4M"), y)].fg, Color::DarkGray);
    assert_eq!(buf[(column_of("↓2"), y)].fg, Color::Yellow);
    let other = y - 1;
    assert_eq!(buf[(column_of("feat/two"), other)].bg, Color::Reset);
}

#[test]
fn the_row_under_the_mouse_is_hovered_keeping_its_colors_and_the_selection_wins() {
    use ratatui::style::{Color, Modifier};
    let mut dash = build_colored_worktrees();
    let (y, line) = find_row(&render(&mut dash, 60, 10), "feat/two");
    let x = locate_column(&line, "feat/two");
    let cells = |dash: &mut Dashboard| {
        let mut buf = Buffer::empty(Rect::new(0, 0, 60, 10));
        dash.render(buf.area, &mut buf, NOW);
        buf
    };
    dash.hover = Some((40, y));
    let hovered = cells(&mut dash);
    assert_eq!(hovered[(x, y)].bg, Color::Rgb(0x22, 0x25, 0x2e));
    assert_eq!(hovered[(x, y)].fg, Color::LightGreen);
    assert_eq!(hovered[(locate_column(&line, "↓2"), y)].fg, Color::Yellow);
    assert!(!hovered[(x, y)].modifier.contains(Modifier::REVERSED));
    assert_eq!(hovered[(x, y - 1)].bg, Color::Reset);
    assert_eq!(dash.click(40, y, NOW), None);
    let selected = cells(&mut dash);
    assert_eq!(selected[(x, y)].bg, Color::Rgb(40, 44, 56));
    assert_eq!(selected[(x, y)].fg, Color::LightGreen);
}

#[test]
fn the_pointer_changes_only_when_the_mouse_enters_or_leaves_a_target() {
    let mut dash = build_colored_worktrees();
    let (y, _) = find_row(&render(&mut dash, 60, 10), "feat/two");
    assert_eq!(dash.track_pointer(), None);
    let positions = [
        ((10, y), Some(true)),
        ((20, y - 1), None),
        ((10, 0), Some(false)),
        ((30, 0), None),
        ((10, y), Some(true)),
    ];
    let shapes: Vec<Option<bool>> = positions
        .iter()
        .map(|(at, _)| {
            dash.hover = Some(*at);
            render(&mut dash, 60, 10);
            dash.track_pointer()
        })
        .collect();
    assert_eq!(shapes, positions.map(|(_, shape)| shape));
    assert_eq!(dash.key("?"), None);
    render(&mut dash, 60, 10);
    assert_eq!(
        dash.track_pointer(),
        Some(false),
        "the help covers the rows"
    );
}

#[test]
fn the_work_pane_buttons_wrap_left_aligned_and_hit_where_they_are_drawn() {
    let mut dash = work_pane();
    dash.look.compact = Compact::Never;
    let screen = render(&mut dash, 80, 30);
    let lines: Vec<&str> = screen.lines().collect();
    assert!(
        lines[2].starts_with(" ▗") && text::width(lines[2].trim_end()) < 78,
        "{screen}"
    );
    assert!(
        lines[5].starts_with(" ▗") && text::width(lines[5]) < 78,
        "{screen}"
    );
    dash.press(57, 3);
    assert_eq!(dash.release(57, 3, NOW), None);
    assert_eq!(
        dash.confirm.as_ref().unwrap().question,
        "Ask the agent to rebase on origin/main (3 commits behind)?"
    );
}

#[test]
fn the_work_pane_buttons_turn_compact_when_one_line_does_not_hold_them_and_hit_where_drawn() {
    let mut dash = work_pane();
    let screen = render(&mut dash, 80, 30);
    let lines: Vec<&str> = screen.lines().collect();
    let row = lines.iter().position(|l| l.contains("Rebase b")).unwrap();
    assert!(!lines[row - 1].contains('▗'), "{screen}");
    assert!(!lines[row + 1].contains('▝'), "{screen}");
    let x = lines[row]
        .find("Rebase")
        .map(|b| lines[row][..b].chars().count())
        .unwrap() as u16;
    dash.press(x, row as u16);
    assert_eq!(dash.release(x, row as u16, NOW), None);
    assert_eq!(
        dash.confirm.as_ref().unwrap().question,
        "Ask the agent to rebase on origin/main (3 commits behind)?"
    );
}

fn build_tasks() -> Dashboard {
    let tasks = LayerText {
        file: None,
        text: r#"
[panels.actions]
title = "Actions"
widget = "buttons"
buttons = [{ key = "t", label = "Tasks", kind = "task", action = "dropdown", source = "plugin:zed/tasks" }]

[[views.master.layouts]]
when = "true"
root = { col = ["actions"] }
"#
        .to_owned(),
    };
    let def = Definitions::load(&[
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        },
        tasks,
    ])
    .unwrap();
    let mut dash = Dashboard::new(def, "master", "demo");
    dash.set_data(
        "plugin:zed/tasks",
        serde_json::from_value(json!({
            "items": [
                {"label": "cargo build", "run": "cd a && cargo build"},
                {"command": "Build docs", "run": "make docs"},
                {"label": "test", "run": "cargo test"},
            ],
            "meta": {"file": ".zed/tasks.json"},
        }))
        .unwrap(),
    );
    dash
}

#[test]
fn a_dropdown_button_filters_its_tasks_and_runs_the_selected_one_in_a_pane() {
    let mut dash = build_tasks();
    assert!(
        dash.sources(60, 20)
            .contains(&"plugin:zed/tasks".to_owned())
    );
    render(&mut dash, 60, 20);
    assert_eq!(dash.key("t"), None);
    assert_eq!(
        ["b", "U", "Down"].map(|key| dash.key(key)),
        [None, None, None]
    );
    assert_eq!(
        dash.key("Enter"),
        Some(Request::Run {
            argv: vec!["sh".to_owned(), "-c".to_owned(), "make docs".to_owned()],
            pane: true,
            label: Some("Build docs".to_owned()),
        })
    );
    assert_eq!(dash.key("t"), None, "closed: t opens it again");
    assert_eq!(dash.key("x"), None);
    assert_eq!(dash.key("Enter"), None, "no match runs nothing");
}

#[test]
fn the_open_dropdown_draws_under_its_button_and_a_click_outside_closes_it() {
    use ratatui::style::Color;
    let mut dash = build_tasks();
    dash.look.icons = false;
    render(&mut dash, 44, 16);
    dash.key("t");
    dash.key("b");
    let screen = render(&mut dash, 44, 16);
    let lines: Vec<&str> = screen.lines().collect();
    assert_eq!(
        lines[5..=13],
        [
            "│ ╭─────────────────────────────────╮      │",
            "╰─│ Tasks     zed · .zed/tasks.json │──────╯",
            "  │ › b▏                        2/3 │",
            "  ├─────────────────────────────────┤",
            "  │▏▶ cargo build                  ▕│",
            "  │ * Build docs                    │",
            "  ├─────────────────────────────────┤",
            "  │ ↑↓ move · Enter run · Esc close │",
            "  ╰─────────────────────────────────╯",
        ],
        "{screen}"
    );
    let area = Rect::new(0, 0, 44, 16);
    let mut buf = Buffer::empty(area);
    dash.render(area, &mut buf, NOW);
    assert!(
        (5..=13).all(|y| (2..37).all(|x| buf[(x, y)].bg == Color::Reset)),
        "the box paints no background"
    );
    dash.press(40, 14);
    assert_eq!(dash.release(40, 14, NOW), None);
    assert!(!render(&mut dash, 44, 16).contains("Enter run"));
}

#[test]
fn a_toggle_filter_button_on_the_parent_shows_and_hides_a_sections_filtered_rows() {
    let issues = LayerText {
        file: None,
        text: r#"
[panels.issues]
title = "Issues"
widget = "sections"
sections = ["issues_stories"]
buttons = [{ key = "h", label = "Toggle hidden", action = "toggle_filter", target = "issues_stories" }]

[panels.issues_stories]
title = "Stories"
widget = "list"
source = "plugin:issues/notion.stories"
filter = "hidden != true"
line = "{title}"

[[views.master.layouts]]
when = "true"
root = { col = ["issues"] }
"#
        .to_owned(),
    };
    let def = Definitions::load(&[
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        },
        issues,
    ])
    .unwrap();
    let mut dash = Dashboard::new(def, "master", "demo");
    dash.set_data(
        "plugin:issues/notion.stories",
        records(json!([
            {"title": "Ready story"},
            {"title": "Backlog story", "hidden": true},
        ])),
    );
    let screen = render(&mut dash, 60, 12);
    assert!(
        screen.contains("Ready story") && !screen.contains("Backlog story"),
        "{screen}"
    );
    assert_eq!(dash.key("h"), None);
    let screen = render(&mut dash, 60, 12);
    assert!(
        screen.contains("Ready story") && screen.contains("Backlog story"),
        "{screen}"
    );
    assert_eq!(dash.key("h"), None);
    assert!(!render(&mut dash, 60, 12).contains("Backlog story"));
}
