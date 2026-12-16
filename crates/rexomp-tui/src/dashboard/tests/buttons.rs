use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use serde_json::json;

use super::{NOW, records, render, work_pane};
use crate::button::Compact;
use crate::dashboard::{Dashboard, Request};
use crate::def::{DEFAULT, Definitions, LayerText};
use crate::text::{self, plain};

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
fn a_row_button_acts_on_the_focused_row_and_is_hidden_without_one() {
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
    dash.look.compact = Compact::Never;
    dash.set_data(
        "command:tickets",
        records(json!([
            {"title": "first", "url": "https://a"},
            {"title": "second", "url": "https://b"},
            {"title": "third"},
        ])),
    );
    let screen = render(&mut dash, 60, 14);
    assert!(!screen.contains("Open"), "{screen}");
    assert_eq!(dash.key("o"), None);
    dash.key("Tab");
    dash.key("Down");
    let screen = render(&mut dash, 60, 14);
    assert!(screen.contains("Open"), "{screen}");
    assert_eq!(
        dash.key("o"),
        Some(Request::OpenUrl("https://b".to_owned()))
    );
    dash.key("Down");
    let screen = render(&mut dash, 60, 14);
    assert!(!screen.contains("Open"), "{screen}");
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
    let x = lines[3]
        .find("Rebase")
        .map(|b| lines[3][..b].chars().count())
        .unwrap_or_else(|| panic!("{screen}")) as u16;
    dash.press(x, 3);
    assert_eq!(dash.release(x, 3, NOW), None);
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

#[test]
fn one_compact_bar_makes_every_bar_of_the_view_compact() {
    let bars = LayerText {
        file: None,
        text: r#"
[panels.wide]
widget = "buttons"
frame = "none"
buttons = [
  { key = "a", label = "A first wide button", action = "open_url", target = "https://a" },
  { key = "b", label = "A second wide button", action = "open_url", target = "https://b" },
]

[panels.narrow]
widget = "buttons"
frame = "none"
buttons = [{ key = "c", label = "Narrow", action = "open_url", target = "https://c" }]

[views.master]
panes = []

[[views.master.layouts]]
when = "true"
root = { col = ["wide", "narrow"] }
"#
        .to_owned(),
    };
    let def = Definitions::load(&[
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        },
        bars,
    ])
    .unwrap();
    let mut dash = Dashboard::new(def, "master", "demo");
    let screen = render(&mut dash, 40, 12);
    let lines: Vec<&str> = screen.lines().collect();
    assert!(!screen.contains(['▗', '▝']), "{screen}");
    assert!(lines[1].contains("A first wide button"), "{screen}");
    assert!(lines[2].contains("A second wide button"), "{screen}");
    assert!(lines[3].trim().is_empty(), "{screen}");
    assert!(lines[4].contains("Narrow"), "{screen}");
}

#[test]
fn two_stacked_bare_bars_share_one_blank_row_and_the_lower_one_stays_clickable() {
    let bars = LayerText {
        file: None,
        text: r#"
[panels.top]
widget = "buttons"
frame = "none"
buttons = [{ key = "a", label = "Upper", action = "open_url", target = "https://a" }]

[panels.bottom]
widget = "buttons"
frame = "none"
buttons = [{ key = "b", label = "Lower", action = "open_url", target = "https://b" }]

[panels.gone]
widget = "buttons"
frame = "none"
hide_when = "true"
buttons = [{ key = "g", label = "Gone", action = "open_url", target = "https://g" }]

[views.master]
panes = []

[[views.master.layouts]]
when = "true"
root = { col = ["top", "gone", "bottom"] }
"#
        .to_owned(),
    };
    let def = Definitions::load(&[
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        },
        bars,
    ])
    .unwrap();
    let mut dash = Dashboard::new(def, "master", "demo");
    let screen = render(&mut dash, 40, 12);
    let lines: Vec<&str> = screen.lines().collect();
    let upper = lines.iter().position(|l| l.contains("Upper")).unwrap();
    let lower = lines.iter().position(|l| l.contains("Lower")).unwrap();
    assert_eq!(lower, upper + 4, "{screen}");
    assert!(lines[upper + 2].trim().is_empty(), "{screen}");
    let row = u16::try_from(lower).unwrap();
    let x = u16::try_from(
        lines[lower][..lines[lower].find("Lower").unwrap()]
            .chars()
            .count(),
    )
    .unwrap();
    dash.press(x, row);
    assert_eq!(
        dash.release(x, row, NOW),
        Some(Request::OpenUrl("https://b".to_owned()))
    );
}
