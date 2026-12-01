use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use serde_json::{Value, json};

use super::{Dashboard, Request};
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
        "builtin:workers.active",
        records(json!([
            {"slug": "fix-login", "name": "fix-login", "status": "working", "group": "Working", "dot": "●",
             "pr_state": "OPEN", "tab": "open", "age": 754, "model": "anthropic/claude-opus-4-5-20251101",
             "activity": "Running the tests", "worker": "session:s|window:1", "created_at": 1},
            {"slug": "add-export", "name": "add-export", "status": "waiting", "group": "Waiting", "dot": "●",
             "pr_state": null, "tab": "closed", "age": 8040, "model": "sonnet-4-5", "activity": "Waits for your answer",
             "worker": "session:s|window:2", "created_at": 2},
        ])),
    );
    dash.set_data(
        "builtin:workers.done_week",
        records(json!([
            {"slug": "bump-deps", "name": "bump-deps", "dot": "●", "pr_state": "MERGED", "result": "success",
             "age": 3600, "model": "opus-4-5", "worker": "session:s|window:3", "wrapped_at": 5},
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
    dash.set_data("builtin:usage.claude", usage);
    dash.set_data(
        "builtin:prs",
        serde_json::from_value(json!({"meta": {"open": 1}})).unwrap(),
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
    assert!(lines[0].starts_with(" rexomp · demo"), "{narrow}");
    assert!(
        lines[0].ends_with("2 active · 1 done · 1 PR open"),
        "{narrow}"
    );
    // eclips' btop boxes: every framed line is exactly the pane width, right border included.
    assert_eq!(
        lines[1..=7],
        [
            "╭─¹ active ────────────────────────────────────────────────────────────────────╮",
            "│     worker     pr   tab      age model      activity                         │",
            "│   Working                                                                    │",
            "│ 1 ● fix-login  open open     12m opus-4-5   Running the tests                │",
            "│   Waiting                                                                    │",
            "│ 2 ● add-export -    closed  2h14 sonnet-4-5 Waits for your answer            │",
            "╰──────────────────────────────────────────────────────────────────────────────╯",
        ],
        "{narrow}"
    );
    assert_eq!(
        lines[9..=11],
        [
            "│     worker                              pr     result  tab      age model    │",
            "│ 3 ● bump-deps                           merged success         1h00 opus-4-5 │",
            "╰──────────────────────────────────────────────────────────────────────────────╯",
        ],
        "{narrow}"
    );
    assert_eq!(
        [lines[13], lines[15], lines[16]],
        [
            "│ jo… · max · 1 reset available                                                │",
            "│ Week all     ■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■  87%              │",
            "╰─ updated 2m ago · c refresh ─────────────────────────────────────────────────╯",
        ],
        "{narrow}"
    );
    // The reset time is local, so only its place is pinned.
    assert!(
        lines[14]
            .starts_with("│ Session 5h   ■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■  42% ↻ ")
            && lines[14].ends_with("      │"),
        "{narrow}"
    );
    for line in &lines[1..=16] {
        assert_eq!(text::width(line), 80, "{line:?}");
    }
    // No deploy.sh: its panel is hidden.
    assert!(!narrow.contains("next deploy"), "{narrow}");

    // Wide: claude is the right column, and the jump hint goes to the last left panel.
    let wide = render(&mut dash, 140, 14);
    let lines: Vec<&str> = wide.lines().collect();
    assert!(lines[1].starts_with("╭─¹ active ─"), "{wide}");
    let claude_at = lines[1].find("╭─³ claude").unwrap();
    // eclips: claude takes 38% of 140 = 53 columns.
    assert_eq!(text::width(&lines[1][..claude_at]), 87, "{wide}");
    assert!(lines[1].ends_with('╮'), "{wide}");
    assert_eq!(text::width(lines[1]), 140, "{wide}");
    assert!(lines[11].starts_with("╰─ ¹⁻⁹ jump ─"), "{wide}");
}

#[test]
fn keys_jump_and_clicks_hit_rows_and_d_needs_a_digit() {
    let mut dash = master();
    render(&mut dash, 80, 22);
    assert_eq!(
        dash.key("1"),
        Some(Request::Jump("session:s|window:1".to_owned()))
    );
    assert_eq!(
        dash.key("3"),
        Some(Request::Jump("session:s|window:3".to_owned()))
    );
    assert_eq!(dash.key("9"), None);
    assert_eq!(
        dash.click(10, 6),
        Some(Request::Jump("session:s|window:2".to_owned()))
    );
    assert_eq!(
        dash.key("c"),
        Some(Request::Refresh(vec!["builtin:usage.claude".to_owned()]))
    );
    assert_eq!(dash.key("e"), Some(Request::EditDashboard));
    assert_eq!(dash.key("?"), None);
    assert!(dash.help);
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
    let screen = render(&mut dash, 120, 16);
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

#[test]
fn the_work_pane_has_buttons_and_delete_asks_first() {
    let def = Definitions::load(&[LayerText {
        file: None,
        text: DEFAULT.to_owned(),
    }])
    .unwrap();
    let mut dash = Dashboard::new(def, "worker", "demo");
    dash.set_data(
        "builtin:worker.task",
        serde_json::from_value(json!({"text": "Fix the login redirect.",
            "meta": {"kind": "[Fix]", "title": "Fix login", "branch": "fix-login", "slug": "fix-login", "block": "block:w"}}))
        .unwrap(),
    );
    dash.set_data(
        "builtin:worker.pr",
        serde_json::from_value(json!({"meta": {"checked": true}})).unwrap(),
    );
    dash.set_data(
        "builtin:agent.todo",
        records(json!([{"mark": "✓", "content": "Reproduce", "status": "completed"}, {"mark": "◐", "content": "Fix", "status": "in_progress"}])),
    );
    let screen = render(&mut dash, 80, 20);
    assert!(screen.starts_with(" [Fix] Fix login"), "{screen}");
    assert!(screen.contains("✓ Reproduce"), "{screen}");
    // The default design: rexomp 0.x's two-tone pills, 3 rows tall.
    let lines: Vec<&str> = screen.lines().collect();
    assert!(lines[15].starts_with("│▗▄▄▄"), "{screen}");
    assert!(
        lines[16].contains("Finish f")
            && lines[16].contains("Create PR p")
            && lines[16].contains("Delete d"),
        "{screen}"
    );
    assert!(!screen.contains("Open PR"), "{screen}");
    let finish = Request::SendToAgent {
        block: "block:w".to_owned(),
        text: "/rx-wrap".to_owned(),
    };
    // The hit-box is the whole drawn button, its top edge included.
    dash.press(1, 15);
    assert_eq!(dash.release(1, 15), Some(finish.clone()));
    // Down on one button and up on another is no click.
    dash.press(1, 16);
    assert_eq!(dash.release(30, 16), None);
    // Keyboard focus, then Enter.
    assert_eq!(dash.key("Tab"), None);
    assert_eq!(dash.key("Enter"), Some(finish));
    // Hover redraws the button under the mouse.
    let before = render(&mut dash, 80, 20);
    dash.hover = Some((40, 16));
    let mut hovered = Buffer::empty(Rect::new(0, 0, 80, 20));
    dash.render(hovered.area, &mut hovered, NOW);
    let mut plain_buf = Buffer::empty(Rect::new(0, 0, 80, 20));
    dash.hover = None;
    dash.render(plain_buf.area, &mut plain_buf, NOW);
    assert_eq!(plain(&hovered), before);
    assert_ne!(hovered, plain_buf);
    assert_eq!(
        dash.key("f"),
        Some(Request::SendToAgent {
            block: "block:w".to_owned(),
            text: "/rx-wrap".to_owned()
        })
    );
    assert_eq!(dash.key("d"), None);
    assert!(
        dash.confirm
            .as_ref()
            .unwrap()
            .question
            .starts_with("Delete this worker?")
    );
    assert!(render(&mut dash, 80, 20).contains("[y]es / [n]o"));
    assert_eq!(
        dash.key("y"),
        Some(Request::Run {
            argv: [
                "rexomp-next",
                "wrap",
                "--slug",
                "fix-login",
                "--result",
                "cancelled"
            ]
            .map(String::from)
            .to_vec(),
            pane: true
        })
    );
}

#[test]
fn table_columns_drop_by_order_before_the_name_falls_under_its_protection() {
    let mut dash = master();
    let narrow = render(&mut dash, 40, 16);
    let row = narrow.lines().find(|l| l.contains("fix-login")).unwrap();
    // Model (drop 1) and tab (drop 2) went; the name is whole.
    assert!(!row.contains("opus"), "{narrow}");
    assert!(!row.contains("open   open"), "{narrow}");
    assert!(row.contains("fix-login"), "{narrow}");
}
