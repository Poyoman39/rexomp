use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;
use resvg::tiny_skia::Pixmap;
use serde_json::{Value, json};

use super::{Dashboard, NOW, find_row, render};
use crate::button::images::Images;
use crate::dashboard::Request;
use crate::data::SourceData;
use crate::def::Definitions;

const SOURCE: &str = "builtin:agent.subagents";

fn row(kind: &str, id: &str, state: &str, more: Value) -> Value {
    let running = matches!(state, "starting" | "working" | "asking");
    let symbol = match state {
        "starting" => "○",
        "working" => "●",
        "asking" => "▲",
        "done" => "✔",
        "failed" => "✗",
        _ => "■",
    };
    let mut row = json!({
        "agent": "omp", "symbol": symbol, "asks": state == "asking", "kind": kind, "via": if kind == "sub" { "sub" } else { "pane" }, "id": id, "name": id, "title": id,
        "state": state, "model": "-", "effort": "-", "tokens": "-", "cost": "-",
        "shown": false, "running": running, "since": NOW - 95_000,
        "seconds": if running { Value::Null } else { json!(754) },
    });
    row.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    if row["group"].is_null() {
        let is_open = running || row["shown"] == true;
        row["group"] = json!(if is_open { "open" } else { "closed" });
    }
    row
}

fn data(items: Value, blocked: u64) -> SourceData {
    serde_json::from_value(
        json!({ "items": items, "meta": { "running": items.as_array().unwrap().iter()
            .filter(|row| row["running"] == true).count(), "blocked": blocked } }),
    )
    .unwrap()
}

fn panel(items: Value, blocked: u64) -> Dashboard {
    let def = Definitions::load(&Definitions::layers(&[]).unwrap()).unwrap();
    let mut dash = Dashboard::new(def, "subagents", "demo");
    dash.set_data(SOURCE, data(items, blocked));
    dash
}

/// One that works, one that is done but still open, and three closed ones.
fn both_groups() -> Dashboard {
    let omp = json!({"model": "opus-5-6", "effort": "high", "tokens": "48.2k", "cost": "$0.31"});
    panel(
        json!([
            row("sub", "coder", "working", omp),
            row("sub", "tester", "done", json!({"group": "open"})),
            row("sub", "writer", "done", json!({"model": "gpt-6-codex"})),
            row("sub", "linter", "failed", json!({})),
            row("sub", "porter", "stopped", json!({})),
        ]),
        0,
    )
}

fn every_state() -> Dashboard {
    let omp = json!({"model": "anthropic/claude-opus-5-6", "effort": "high", "tokens": "48.2k", "cost": "$0.31"});
    let codex = json!({"model": "gpt-6-codex", "effort": "medium", "tokens": "12.0k"});
    panel(
        json!([
            row("sub", "reviewer", "asking", omp.clone()),
            row(
                "sub",
                "coder",
                "working",
                json!({"model": "opus-5-6", "shown": true, "tokens": "1.2M"})
            ),
            row("sub", "tester", "starting", json!({})),
            row(
                "native",
                "Explore the parser",
                "working",
                json!({"model": "sonnet-5", "tokens": "812"})
            ),
            row("sub", "writer", "done", codex),
            row("sub", "linter", "failed", omp),
            row("sub", "porter", "stopped", json!({})),
            row("native", "Read the docs", "done", json!({})),
        ]),
        1,
    )
}

fn run(argv: &[&str]) -> Option<Request> {
    Some(Request::Run {
        argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
        pane: false,
        zoom: false,
        label: None,
    })
}

#[test]
fn every_state_shows_with_its_columns() {
    let mut dash = every_state();
    let text = render(&mut dash, 86, 12);
    let title = text.lines().next().unwrap();
    assert!(title.contains("4 running · 1 asking you") && !title.contains('⏎'));
    for (name, parts) in [
        (
            "reviewer",
            &["▲", "asking", "opus-5-6", "high", "48.2k", "$0.31", "1m"][..],
        ),
        ("▸coder", &["●", "working", "1.2M", "-", "1m"]),
        ("tester", &["○", "starting"]),
        ("Explore the parser", &["●", "sonnet-5", "812"]),
        ("writer", &["✔", "done", "gpt-6-codex", "12.0k", "-", "12m"]),
        ("linter", &["✗", "failed"]),
        ("porter", &["■", "stopped"]),
        ("Read the docs", &["✔", "done"]),
    ] {
        let line = find_row(&text, name).1;
        assert!(parts.iter().all(|part| line.contains(part)), "{line}");
    }
    assert!(dash.ticks(86, 12));
}

/// The buttons as drawn, `key label`, left to right.
fn footer(dash: &Dashboard) -> Vec<String> {
    dash.get_bar_buttons()
        .map(|(_, face)| format!("{} {}", face.key, face.label))
        .collect()
}

#[test]
fn the_first_button_opens_the_selected_one_or_hides_it() {
    let shown = json!({"shown": true});
    for (kind, more, buttons, verb) in [
        (
            "sub",
            json!({}),
            &["Enter Show", "t Tab", "x Stop"][..],
            "show",
        ),
        ("sub", shown.clone(), &["h Hide", "t Tab", "x Stop"], "hide"),
        ("native", json!({}), &["Enter View"], "show"),
        ("native", shown, &["h Close"], "hide"),
    ] {
        let mut dash = panel(json!([row(kind, "one", "working", more)]), 0);
        let text = render(&mut dash, 60, 8);
        assert_eq!(footer(&dash), buttons);
        let key = &buttons[0][..buttons[0].find(' ').unwrap()];
        let sign = if key == "Enter" { "⏎" } else { key };
        assert!(text.lines().last().unwrap().contains(sign), "{text}");
        let via = if kind == "sub" { "sub" } else { "pane" };
        let expected = run(&["rexomp", via, verb, "one"]);
        let (rect, _) = dash.get_bar_buttons().next().unwrap();
        assert_eq!(dash.click(rect.x + 1, rect.y, NOW), expected);
        assert_eq!(dash.key(key), expected);
    }
}

#[test]
fn a_narrow_footer_keeps_one_line_and_its_first_button_longest() {
    let all = ["Enter Show", "t Tab", "x Stop"];
    let mut last = all.len();
    for width in (14..60).rev() {
        let mut dash = every_state();
        let text = render(&mut dash, width, 12);
        let buttons = footer(&dash);
        assert!(!buttons.is_empty() && buttons.len() <= last, "{width}");
        assert_eq!(buttons, all[..buttons.len()], "{width}");
        assert!(text.contains("Show"), "{width}: {text}");
        last = buttons.len();
        assert_eq!(dash.key("t"), run(&["rexomp", "sub", "open", "reviewer"]));
    }
    assert_eq!(last, 1);
}

#[test]
fn a_strip_of_8_rows_still_lists_four() {
    let mut dash = every_state();
    let text = render(&mut dash, 120, 8);
    let names = ["reviewer", "coder", "tester", "Explore the parser"];
    assert!(names.iter().all(|name| text.contains(name)));
    assert!(text.contains("Stop") && text.contains("Tab"));
}

#[test]
fn a_narrow_panel_keeps_the_names_states_and_times() {
    let mut dash = every_state();
    let text = render(&mut dash, 30, 14);
    let line = find_row(&text, "reviewer").1;
    assert!(line.contains("▲") && line.contains("asking") && line.contains("1m"));
    assert!(text.contains("Explore"));
    // The model outlasts the tokens.
    let text = render(&mut dash, 48, 14);
    assert!(text.contains("model") && !text.contains("tokens"), "{text}");
}

#[test]
fn enter_shows_the_first_row_at_once_and_a_native_one_its_view() {
    let mut dash = every_state();
    render(&mut dash, 60, 14);
    assert_eq!(
        dash.key("Enter"),
        run(&["rexomp", "sub", "show", "reviewer"])
    );
    (0..3).for_each(|_| assert_eq!(dash.key("Down"), None));
    render(&mut dash, 60, 14);
    assert_eq!(
        dash.key("Enter"),
        run(&["rexomp", "pane", "show", "Explore the parser"])
    );
    assert_eq!((dash.key("t"), dash.key("x")), (None, None));
    assert!(dash.confirm.is_none());
    dash.key("Esc");
    render(&mut dash, 60, 14);
    assert_eq!(
        dash.key("Enter"),
        run(&["rexomp", "sub", "show", "reviewer"])
    );
}

#[test]
fn a_sub_opens_in_a_tab_hides_when_shown_and_stops_once_confirmed() {
    let mut dash = every_state();
    render(&mut dash, 60, 14);
    assert_eq!(dash.key("h"), None);
    assert_eq!(dash.key("t"), run(&["rexomp", "sub", "open", "reviewer"]));
    dash.key("Down");
    render(&mut dash, 60, 14);
    assert_eq!(dash.key("h"), run(&["rexomp", "sub", "hide", "coder"]));
    assert_eq!(dash.key("x"), None);
    assert_eq!(dash.confirm.as_ref().unwrap().question, "Stop coder?");
    assert_eq!(dash.key("y"), run(&["rexomp", "sub", "stop", "coder"]));
    (0..3).for_each(|_| assert_eq!(dash.key("Down"), None));
    render(&mut dash, 60, 14);
    assert_eq!(dash.key("x"), None);
    assert!(dash.confirm.is_none(), "writer is done");
}

/// The buffer's text at `(x, y)`, `width` columns.
fn text_at(buf: &Buffer, x: u16, y: u16, width: u16) -> String {
    (x..x + width).map(|x| buf[(x, y)].symbol()).collect()
}

fn draw(dash: &mut Dashboard, width: u16, height: u16) -> Buffer {
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    dash.render(area, &mut buf, NOW);
    buf
}

/// The lines of a render, without the spaces at their end.
fn lines(text: &str) -> Vec<&str> {
    text.lines().map(str::trim_end).collect()
}

#[test]
fn each_state_has_its_card() {
    let mut dash = every_state();
    let text = render(&mut dash, 44, 29);
    assert_eq!(
        lines(&text)[..28],
        [
            " 4 running · 1 asking you ─────────────────",
            "",
            "  π    reviewer                ▲ asking you",
            "       opus-5-6 · high · 48.2k · $0.31 · 1m",
            "",
            "  π    coder ▸                    ● working",
            "       opus-5-6 · 1.2M · 1m",
            "",
            "  π    tester                    ○ starting",
            "       1m",
            "",
            "  π    Explore the parser         ● working",
            "       sonnet-5 · 812 · 1m",
            "",
            " 4 closed ─────────────────────────────────",
            "",
            "  π    writer                        ✔ done",
            "       gpt-6-codex · medium · 12.0k · 12m",
            "",
            "  π    linter                      ✗ failed",
            "       opus-5-6 · 48.2k · $0.31 · 12m",
            "",
            "  π    porter                     ■ stopped",
            "       12m",
            "",
            "  π    Read the docs                 ✔ done",
            "       12m",
            "",
        ]
    );
    let (first, _) = dash.get_bar_buttons().next().unwrap();
    assert_eq!((first.x, first.y), (1, 28));
}

#[test]
fn the_closed_ones_come_after_a_rule_between_the_cards() {
    let text = render(&mut both_groups(), 60, 20);
    let rule = |title: &str| format!(" {title} {}", "─".repeat(57 - title.len()));
    let (title, closed) = (rule("1 running"), rule("3 closed"));
    assert_eq!(
        lines(&text)[..19],
        [
            title.as_str(),
            "",
            "  π    coder                                      ● working",
            "       opus-5-6 · high · 48.2k · $0.31 · 1m",
            "",
            "  π    tester                                        ✔ done",
            "       12m",
            "",
            closed.as_str(),
            "",
            "  π    writer                                        ✔ done",
            "       gpt-6-codex · 12m",
            "",
            "  π    linter                                      ✗ failed",
            "       12m",
            "",
            "  π    porter                                     ■ stopped",
            "       12m",
            "",
        ]
    );
}

/// Two that work and three closed ones, of two definitions.
fn titled() -> Dashboard {
    let sub = |id: &str, state: &str, name: &str, title: &str, model: &str| {
        let more = json!({"name": name, "definition": name, "title": title, "model": model,
            "effort": "medium", "tokens": "48.2k", "cost": "$0.31"});
        row("sub", id, state, more)
    };
    panel(
        json!([
            sub("a", "working", "task", "Fix parser tests", "opus-5-6"),
            sub(
                "b",
                "working",
                "task",
                "Document the sub commands",
                "opus-5-6"
            ),
            sub(
                "c",
                "done",
                "scout",
                "Find who reads the inbox",
                "gemini-helium-low-preview"
            ),
            sub(
                "d",
                "done",
                "scout",
                "List the callers of post_to",
                "sonnet-5"
            ),
            sub("e", "failed", "scout", "Trace the ping format", "sonnet-5"),
        ]),
        0,
    )
}

#[test]
fn a_card_starts_with_its_title_and_drops_the_definition_last() {
    let details = |width: u16| {
        let text = render(&mut titled(), width, 20);
        [3, 11].map(|y| lines(&text)[y].trim_start().to_owned())
    };
    let text = render(&mut titled(), 60, 20);
    assert_eq!(
        lines(&text)[5],
        "  π    Document the sub commands                  ● working"
    );
    assert_eq!(
        details(60),
        [
            "task · opus-5-6 · medium · 48.2k · $0.31 · 1m",
            "scout · gemini-helium-low-preview · 48.2k · 12m",
        ]
    );
    assert_eq!(details(28), ["task · opus-5-6 · 1m", "scout · 12m"]);
}

#[test]
fn a_row_has_its_definition_in_a_column_that_goes_first() {
    let text = render(&mut titled(), 100, 8);
    let labels = lines(&text)[1];
    assert!(labels.contains("title") && labels.contains("name"));
    let line = find_row(&text, "Fix parser tests").1;
    assert!(line.contains(" task ") && line.contains(" medium "));
    let text = render(&mut titled(), 70, 8);
    let line = find_row(&text, "Fix parser tests").1;
    assert!(
        !line.contains("task") && line.contains("opus-5-6"),
        "{line}"
    );
    let text = render(&mut titled(), 34, 8);
    assert!(
        text.contains("Fix parser tests") && !text.contains("opus"),
        "{text}"
    );
    let mut dash = titled();
    render(&mut dash, 60, 20);
    dash.key("x");
    assert_eq!(dash.confirm.unwrap().question, "Stop Fix parser tests?");
}

#[test]
fn the_rule_shows_only_while_one_is_closed_and_under_the_title_when_all_are() {
    let mut dash = panel(json!([row("sub", "one", "working", json!({}))]), 0);
    assert!(!render(&mut dash, 60, 12).contains("closed"));
    let rows = ["one", "two"].map(|id| row("sub", id, "done", json!({})));
    let text = render(&mut panel(json!(rows), 0), 60, 12);
    let lines = lines(&text);
    assert!(lines[0].starts_with(" 0 running ─") && lines[2].starts_with(" 2 closed ─"));
    assert_eq!([lines[1], lines[3], lines[6]], [""; 3]);
    assert!(lines[4].contains("one") && lines[7].contains("two"));
}

#[test]
fn a_low_panel_keeps_the_rule_between_its_rows() {
    let mut dash = both_groups();
    // Five cards and the rule, without an empty line.
    let text = render(&mut dash, 60, 1 + 11 + 1);
    assert!(!text.contains("effort") && lines(&text)[5].starts_with(" 3 closed ─"));
    let text = render(&mut dash, 60, 1 + 10 + 1);
    let shown = lines(&text);
    assert!(shown[1].contains("effort") && shown[3].contains("tester"));
    assert!(shown[4].starts_with(" 3 closed ─") && shown[5].contains("writer"));
    // The rule is not one of those left out.
    let text = render(&mut dash, 60, 7);
    let shown = lines(&text);
    assert!(shown[4].starts_with(" 3 closed ─"));
    assert_eq!(shown[5], "   … 3 more");
}

#[test]
fn the_selection_skips_the_rule_and_follows_its_subagent() {
    let mut dash = both_groups();
    let selected = |dash: &mut Dashboard| {
        let buf = draw(dash, 60, 20);
        let lit = (0..20).find(|&y| buf[(0, y)].bg == Color::Rgb(0x28, 0x2c, 0x38));
        text_at(&buf, 7, lit.unwrap(), 6)
    };
    assert_eq!(selected(&mut dash), "coder ");
    dash.key("Down");
    dash.key("Down");
    assert_eq!(selected(&mut dash), "writer");
    dash.press(3, 8);
    assert_eq!(dash.release(3, 8, NOW), None);
    assert_eq!(dash.click(3, 8, NOW), None);
    assert_eq!(selected(&mut dash), "writer");
    dash.key("Up");
    assert_eq!(selected(&mut dash), "tester");
    assert_eq!(dash.key("t"), run(&["rexomp", "sub", "open", "tester"]));

    let ended = json!([
        row("sub", "newer", "working", json!({})),
        row("sub", "coder", "working", json!({})),
        row("sub", "writer", "done", json!({})),
        row("sub", "tester", "done", json!({})),
    ]);
    dash.set_data(SOURCE, data(ended, 0));
    assert_eq!(selected(&mut dash), "tester");
    assert_eq!(dash.key("t"), None);
}

#[test]
fn a_closed_sub_has_nothing_to_do_and_a_closed_native_one_its_view() {
    let rows = json!([
        row("sub", "one", "done", json!({})),
        row("native", "two", "done", json!({})),
    ]);
    let mut dash = panel(rows, 0);
    let text = render(&mut dash, 60, 12);
    assert!(footer(&dash).is_empty());
    for key in ["Enter", "t", "h", "x"] {
        assert_eq!(dash.key(key), None, "{key}");
    }
    assert_eq!(
        (dash.click(10, 4, NOW), dash.click(10, 4, NOW)),
        (None, None)
    );
    assert!(dash.confirm.is_none());
    dash.key("Down");
    let with_button = render(&mut dash, 60, 12);
    assert_eq!(footer(&dash), ["Enter View"]);
    assert_eq!(dash.key("Enter"), run(&["rexomp", "pane", "show", "two"]));
    assert_eq!(lines(&text)[..11], lines(&with_button)[..11]);
}

/// The columns of every card at any width: its icon, its two lines, and its state.
#[test]
fn cards_share_their_columns_whatever_the_name_the_state_and_the_icon() {
    let png = Pixmap::new(6, 6).unwrap().encode_png().unwrap();
    for (width, has_images) in [28, 34, 49, 70, 79]
        .into_iter()
        .flat_map(|width| [(width, false), (width, true)])
    {
        let states = ["starting", "working", "asking", "done", "failed", "stopped"];
        let rows: Vec<Value> = states
            .iter()
            .enumerate()
            .map(|(n, state)| {
                let more = json!({"title": "name-".repeat(1 + n * 3), "shown": n % 2 == 0,
                    "model": "m", "agent": if n == 1 { "" } else { "omp" }, "group": "open"});
                row("sub", &n.to_string(), state, more)
            })
            .collect();
        let mut dash = panel(json!(rows), 1);
        if has_images {
            dash.look.images = true;
            dash.images = Some(Images::with_cell((8, 17)));
            dash.set_tiles([("omp".to_owned(), png.clone())].into());
        }
        let buf = draw(&mut dash, width, 21);
        for (n, state) in states.iter().enumerate() {
            let y = 2 + 3 * u16::try_from(n).unwrap();
            for y in [y, y + 1] {
                assert_eq!(text_at(&buf, 0, y, 1), " ");
                assert_eq!(text_at(&buf, 5, y, 2), "  ");
                assert_eq!(text_at(&buf, width - 1, y, 1), " ");
            }
            assert_eq!(text_at(&buf, 7, y, 1), "n");
            assert_eq!(text_at(&buf, 7, y + 1, 5), "m · 1");
            let state = match *state {
                "asking" => "asking you",
                state => state,
            };
            let start = width - 1 - 2 - u16::try_from(state.len()).unwrap();
            assert_eq!(text_at(&buf, start + 2, y, width - start - 3), state);
            assert_eq!(text_at(&buf, start - 2, y, 2), "  ");
            let name = text_at(&buf, 7, y, start - 9);
            let name = name.trim_end();
            assert_eq!(name.ends_with(" ▸"), n % 2 == 0, "{width}: {name}");
            let whole = "name-".repeat(1 + n * 3);
            let is_cut = name.trim_end_matches(" ▸") != whole;
            assert_eq!(name.contains('…'), is_cut, "{width}: {name}");
            assert_eq!(text_at(&buf, 0, y + 2, width).trim(), "", "empty line");
        }
    }
}

#[test]
fn a_low_panel_drops_the_empty_lines_then_the_cards() {
    // The lines from the title to the first card, between two, and below the last one.
    let find = |room: u16| {
        let mut dash = every_state();
        let text = render(&mut dash, 60, room + 2);
        let y = |name: &str| find_row(&text, name).0;
        let (footer, _) = dash.get_bar_buttons().next().unwrap();
        let is_card = !text.contains("title");
        let below = footer.y - y("Read the docs") - 2;
        is_card.then(|| (y("reviewer") - 1, y("coder") - y("reviewer") - 2, below))
    };
    assert_eq!(find(28), Some((1, 1, 2)));
    assert_eq!(find(27), Some((1, 1, 1)));
    assert_eq!(find(26), Some((1, 1, 0)));
    assert_eq!(find(25), Some((0, 1, 0)));
    assert_eq!(find(24), Some((0, 0, 7)));
    assert_eq!(find(17), Some((0, 0, 0)));
    let mut dash = every_state();
    assert!(render(&mut dash, 60, 16 + 2).contains("title"));
}

#[test]
fn a_narrow_card_drops_its_details_in_order_and_a_narrower_panel_keeps_rows() {
    let all = json!({"model": "opus-5-6", "effort": "high", "tokens": "48.2k", "cost": "$0.31"});
    let details = |width: u16| {
        let mut dash = panel(json!([row("sub", "a-long-name", "asking", all.clone())]), 1);
        let text = render(&mut dash, width, 8);
        lines(&text)[3].trim_start().to_owned()
    };
    assert_eq!(details(44), "opus-5-6 · high · 48.2k · $0.31 · 1m");
    assert_eq!(details(43), "opus-5-6 · 48.2k · $0.31 · 1m");
    assert_eq!(details(36), "opus-5-6 · 48.2k · 1m");
    assert_eq!(details(28), "opus-5-6 · 1m");
    let long = json!({"model": "gemini-helium-low-preview", "tokens": "48.2k"});
    let mut dash = panel(json!([row("sub", "one", "working", long)]), 0);
    let text = render(&mut dash, 34, 8);
    assert_eq!(lines(&text)[3], "       gemini-helium-low-pr… · 1m");
    let mut dash = panel(json!([row("sub", "a-long-name", "asking", all.clone())]), 1);
    let text = render(&mut dash, 28, 8);
    assert_eq!(lines(&text)[2], "  π    a-lon…  ▲ asking you");
    assert!(lines(&render(&mut dash, 27, 8))[2].starts_with(" ▲ a-long"));
}

#[test]
fn a_card_is_selected_whole_by_key_or_by_a_click_on_either_line() {
    let selected = |buf: &Buffer| -> Vec<u16> {
        let is_lit = |x: u16, y: u16| buf[(x, y)].bg == Color::Rgb(0x28, 0x2c, 0x38);
        let lit = |y: u16| (0..buf.area.width).filter(|&x| is_lit(x, y)).count();
        let whole = usize::from(buf.area.width);
        assert!((0..buf.area.height).all(|y| [0, whole].contains(&lit(y))));
        (0..buf.area.height).filter(|&y| lit(y) > 0).collect()
    };
    let mut dash = every_state();
    assert_eq!(selected(&draw(&mut dash, 44, 29)), [2, 3]);
    dash.key("Down");
    assert_eq!(selected(&draw(&mut dash, 44, 29)), [5, 6]);
    for (x, y, lit, via, id) in [
        (2, 8, [8, 9], "sub", "tester"),
        (30, 12, [11, 12], "pane", "Explore the parser"),
    ] {
        assert_eq!(dash.click(x, y, NOW), None);
        assert_eq!(selected(&draw(&mut dash, 44, 29)), lit);
        let show = run(&["rexomp", via, "show", id]);
        assert_eq!(dash.key("Enter"), show);
        assert_eq!(dash.click(x, y, NOW + 100), show);
    }
    // The empty line between two cards is nobody's.
    dash.press(10, 4);
    assert_eq!(dash.release(10, 4, NOW), None);
    assert_eq!(selected(&draw(&mut dash, 44, 29)), [11, 12]);
}

#[test]
fn rows_scroll_to_the_selected_one_when_the_cards_do_not_fit() {
    let mut dash = every_state();
    render(&mut dash, 60, 8);
    assert_eq!(dash.key("Up"), None);
    let text = render(&mut dash, 60, 8);
    assert!(text.contains("Read the") && !text.contains("reviewer"));
    // With room again, the cards start from the first one, the selection kept.
    let text = render(&mut dash, 60, 26);
    assert!(text.contains("reviewer"));
    assert_eq!(
        dash.key("Enter"),
        run(&["rexomp", "pane", "show", "Read the docs"])
    );
    dash.scroll(10, 5, 1);
    assert!(render(&mut dash, 60, 26).contains("reviewer"));
}

#[test]
fn a_harness_has_its_image_once_it_came_and_its_symbol_without() {
    let agents = ["omp", "claude", "codex", "agy", ""];
    let rows: Vec<Value> = agents
        .iter()
        .map(|agent| {
            row(
                "sub",
                &format!("on-{agent}"),
                "working",
                json!({"agent": agent}),
            )
        })
        .collect();
    let mut dash = panel(json!(rows), 0);
    let icons = |buf: &Buffer| [2, 5, 8, 11, 14].map(|y| buf[(2, y)].symbol().to_owned());
    let symbols = ["π", "✻", "⬡", "Λ", "•"];
    assert!(!dash.wants_tiles());
    dash.look.images = true;
    dash.images = Some(Images::with_cell((8, 17)));
    assert!(dash.wants_tiles());
    assert_eq!(icons(&draw(&mut dash, 40, 20)), symbols);

    let png = Pixmap::new(6, 6).unwrap().encode_png().unwrap();
    let tiles = [("omp", png.clone()), ("codex", b"no png".to_vec())];
    dash.set_tiles(tiles.map(|(name, png)| (name.to_owned(), png)).into());
    for _ in 0..2 {
        let buf = draw(&mut dash, 40, 20);
        let shown = icons(&buf);
        assert!(shown[0].starts_with('\u{10EEEE}'), "{shown:?}");
        assert_eq!(shown[1..], symbols[1..]);
        // Four by two cells, on the highlight of the selected card.
        for (x, y) in Rect::new(1, 2, 4, 2).positions().map(|at| (at.x, at.y)) {
            assert!(buf[(x, y)].symbol().starts_with('\u{10EEEE}'));
            assert_eq!(buf[(x, y)].bg, Color::Rgb(0x28, 0x2c, 0x38));
        }
        assert_eq!(text_at(&buf, 5, 2, 8), "  on-omp");
    }
    dash.look.images = false;
    assert_eq!(icons(&draw(&mut dash, 40, 20)), symbols);
}
