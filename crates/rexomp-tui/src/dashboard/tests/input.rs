use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use serde_json::json;

use super::{NOW, build_colored_worktrees, find_row, master, records, render, work_pane};
use crate::dashboard::{DOUBLE_CLICK_MS, Dashboard, Request};
use crate::def::{DEFAULT, Definitions, LayerText};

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
    assert_eq!(dash.release(10, 7, NOW + DOUBLE_CLICK_MS), None);
    dash.press(10, 5);
    assert_eq!(dash.release(10, 5, NOW + DOUBLE_CLICK_MS + 100), None);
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
        zoom: false,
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
fn the_pr_number_in_the_pr_title_and_p_open_the_pr() {
    let mut dash = work_pane();
    let screen = render(&mut dash, 80, 40);
    let (y, line) = screen
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("PR #7 p█ ·"))
        .unwrap_or_else(|| panic!("{screen}"));
    let column =
        |text: &str| u16::try_from(line[..line.find(text).unwrap()].chars().count()).unwrap();
    let y = u16::try_from(y).unwrap();
    let pr = Some(Request::OpenUrl("https://github.com/o/r/pull/7".to_owned()));
    dash.press(column("PR #7"), y);
    assert_eq!(dash.release(column("PR #7"), y, NOW), pr);
    dash.press(column("█ ·") + 2, y);
    assert_eq!(dash.release(column("█ ·") + 2, y, NOW), None);
    assert_eq!(dash.key("p"), pr);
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
            zoom: false,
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
fn a_run_button_with_zoom_runs_in_a_zoomed_pane() {
    let zoomed = LayerText {
        file: None,
        text: r#"
[panels.actions]
title = "Actions"
widget = "buttons"
buttons = [{ key = "z", label = "Dev", action = "run", command = ["npm", "run", "dev"], pane = true, zoom = true }]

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
        zoomed,
    ])
    .unwrap();
    let mut dash = Dashboard::new(def, "master", "demo");
    render(&mut dash, 80, 20);
    assert_eq!(
        dash.key("z"),
        Some(Request::Run {
            argv: ["npm", "run", "dev"].map(String::from).to_vec(),
            pane: true,
            zoom: true,
            label: None,
        })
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
            zoom: false,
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
fn the_heading_eye_icon_and_a_keys_binding_show_and_hide_a_sections_filtered_rows() {
    let issues = LayerText {
        file: None,
        text: r#"
[panels.issues]
title = "Issues"
widget = "sections"
sections = ["issues_stories"]
keys = { h = { action = "toggle_filter", target = "issues_stories" } }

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
        screen.contains("Ready story")
            && !screen.contains("Backlog story")
            && screen.contains('\u{f070}'),
        "{screen}"
    );
    let heading = screen.lines().find(|l| l.contains("Stories")).unwrap();
    assert!(
        heading
            .split_once("Stories")
            .is_some_and(|(_, after)| after.starts_with(' ')),
        "{heading:?}"
    );
    assert_eq!(dash.key("h"), None);
    let screen = render(&mut dash, 60, 12);
    assert!(
        screen.contains("Ready story")
            && screen.contains("Backlog story")
            && screen.contains('\u{f06e}')
            && !screen.contains('\u{f070}'),
        "{screen}"
    );
    assert_eq!(dash.key("h"), None);
    let screen = render(&mut dash, 60, 12);
    assert!(
        !screen.contains("Backlog story") && screen.contains('\u{f070}'),
        "{screen}"
    );
    let (y, x) = screen
        .lines()
        .enumerate()
        .find_map(|(y, line)| line.chars().position(|c| c == '\u{f070}').map(|x| (y, x)))
        .unwrap();
    let (column, row) = (u16::try_from(x).unwrap(), u16::try_from(y).unwrap());
    dash.press(column, row);
    assert_eq!(dash.release(column, row, NOW), None);
    assert!(render(&mut dash, 60, 12).contains("Backlog story"));
}
