use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::{NOW, build_colored_worktrees, find_row, render, work_pane};
use crate::dashboard::Dashboard;
use crate::def::{DEFAULT, Definitions, LayerText};
use crate::text::plain;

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
