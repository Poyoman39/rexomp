use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use super::{ButtonStyle, Face, Look, State, demo, draw, place};
use crate::text::plain;
use crate::theme::Theme;

fn button(style: ButtonStyle, icons: bool, state: State) -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, 18, 3));
    let kind = Theme::button_kind("pr").unwrap();
    let face = Face {
        key: "p",
        label: "Open PR",
        kind,
    };
    let area = buf.area;
    draw(&mut buf, area, &face, Look { style, icons }, state);
    buf
}

#[test]
fn every_design_puts_its_icon_label_and_key_where_the_sheet_shows() {
    let cases = [
        (
            ButtonStyle::TopIcon,
            true,
            "╭─ \u{f408} ────────────╮\n│    Open PR     │\n╰──────────── p ─╯\n",
        ),
        (
            ButtonStyle::TopIcon,
            false,
            "╭─ p ────────────╮\n│    Open PR     │\n╰────────────────╯\n",
        ),
        (
            ButtonStyle::Outline,
            true,
            "╭──────────── p ─╮\n│   \u{f408}  Open PR   │\n╰────────────────╯\n",
        ),
        (
            ButtonStyle::Outline,
            false,
            "╭────────────────╮\n│   p  Open PR   │\n╰────────────────╯\n",
        ),
        (
            ButtonStyle::Pill,
            true,
            "▗▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▖\n█\u{f408}   Open PR    p█\n▝▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▘\n",
        ),
        (
            ButtonStyle::Pill,
            false,
            "▗▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▖\n█p     Open PR   █\n▝▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▘\n",
        ),
        (
            ButtonStyle::Notch,
            true,
            "█  ──────────────╮\n█\u{f408}    Open PR    │\n█  ────────── p ─╯\n",
        ),
        (
            ButtonStyle::Notch,
            false,
            "█  ──────────────╮\n█p    Open PR    │\n█  ──────────────╯\n",
        ),
        (
            ButtonStyle::TwoTone,
            true,
            "▗▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▖\n█\u{f408}    Open PR p  █\n▝▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▘\n",
        ),
        (
            ButtonStyle::TwoTone,
            false,
            "▗▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▄▖\n█p     Open PR   █\n▝▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▘\n",
        ),
    ];
    for (style, icons, expected) in cases {
        assert_eq!(
            plain(&button(style, icons, State::default())),
            expected,
            "{} icons={icons}",
            style.name()
        );
    }
}

#[test]
fn every_state_of_every_design_looks_different_in_the_same_place() {
    for style in ButtonStyle::ALL {
        for icons in [true, false] {
            let looks = State::NAMES.map(|name| button(style, icons, State::named(name)));
            for (i, a) in looks.iter().enumerate() {
                // The text stays put whatever the state: the hit-box never moves.
                assert_eq!(
                    plain(a),
                    plain(&looks[0]),
                    "{} {}",
                    style.name(),
                    State::NAMES[i]
                );
                for (j, b) in looks.iter().enumerate().skip(i + 1) {
                    let zero_x_focus = style == ButtonStyle::Outline
                        && (State::NAMES[i], State::NAMES[j]) == ("hover", "selected");
                    assert_eq!(
                        a == b,
                        zero_x_focus,
                        "{} icons={icons}: {} and {}",
                        style.name(),
                        State::NAMES[i],
                        State::NAMES[j]
                    );
                }
            }
        }
    }
}

#[test]
fn no_design_paints_a_background_in_its_first_or_last_column() {
    ButtonStyle::ALL.iter().for_each(|&style| {
        [true, false].iter().for_each(|&icons| {
            State::NAMES.iter().for_each(|name| {
                let buf = button(style, icons, State::named(name));
                let painted =
                    (0..3).any(|y| [0, 17].iter().any(|&x| buf[(x, y)].bg != Color::Reset));
                assert!(
                    !painted,
                    "{} icons={icons} {name} paints an edge",
                    style.name()
                );
            });
        });
    });
}

#[test]
fn a_two_tone_button_at_the_first_column_keeps_its_rounded_corners() {
    let mut buf = Buffer::empty(Rect::new(0, 0, 30, 3));
    let face = Face {
        key: "p",
        label: "Open PR",
        kind: Theme::button_kind("pr").unwrap(),
    };
    draw(
        &mut buf,
        Rect::new(0, 0, 18, 3),
        &face,
        Look::default(),
        State::default(),
    );
    let corners = [(0, 0), (0, 1), (0, 2), (17, 0), (17, 1), (17, 2)].map(|at| buf[at].symbol());
    assert_eq!(corners, ["▗", "█", "▝", "▖", "█", "▘"]);
}

#[test]
fn a_redraw_over_a_drawn_button_looks_like_a_first_draw() {
    ButtonStyle::ALL.iter().for_each(|&style| {
        State::NAMES.iter().for_each(|name| {
            let state = State::named(name);
            let mut redrawn = button(style, true, state);
            let kind = Theme::button_kind("pr").unwrap();
            let face = Face {
                key: "p",
                label: "Open PR",
                kind,
            };
            let area = redrawn.area;
            draw(
                &mut redrawn,
                area,
                &face,
                Look { style, icons: true },
                state,
            );
            assert_eq!(
                redrawn,
                button(style, true, state),
                "{} {name}",
                style.name()
            );
        });
    });
}

#[test]
fn a_wrapping_bar_fills_each_line_and_its_last_line_grows_no_wider_than_the_line_above() {
    assert_eq!(
        place(Rect::new(2, 5, 80, 6), &[18; 6]),
        [
            Rect::new(2, 5, 20, 3),
            Rect::new(23, 5, 19, 3),
            Rect::new(43, 5, 19, 3),
            Rect::new(63, 5, 19, 3),
            Rect::new(2, 8, 20, 3),
            Rect::new(23, 8, 20, 3),
        ]
        .map(Some)
    );
}

#[test]
fn a_bar_on_one_line_keeps_natural_widths_and_one_wider_than_the_bar_is_left_out() {
    assert_eq!(
        place(Rect::new(0, 0, 100, 3), &[18, 20]),
        [Some(Rect::new(0, 0, 18, 3)), Some(Rect::new(19, 0, 20, 3))]
    );
    assert_eq!(place(Rect::new(0, 0, 16, 3), &[18]), [None]);
}

#[test]
fn outline_fills_with_its_kind_color_on_hover_and_disabled_buttons_dim_it() {
    let green = Color::Rgb(47, 167, 77);
    let hover = button(ButtonStyle::Outline, true, State::named("hover"));
    assert_eq!(hover[(8, 1)].bg, green);
    let normal = button(ButtonStyle::Outline, true, State::default());
    assert_eq!(normal[(0, 0)].fg, green);
    assert_eq!(normal[(8, 1)].bg, Color::Reset);
    for style in ButtonStyle::ALL {
        let disabled = button(style, true, State::named("disabled"));
        let colored = disabled.content.iter().any(|cell| {
            [cell.fg, cell.bg]
                .iter()
                .any(|c| matches!(c, Color::Rgb(_, g, _) if *g > 120 && *g != 202))
        });
        assert!(!colored, "{} keeps a color when disabled", style.name());
    }
}

#[test]
fn styles_come_from_the_config_and_an_unknown_one_warns_and_falls_back() {
    for style in ButtonStyle::ALL {
        assert_eq!(Look::from_config(Some(style.name()), None).0.style, style);
    }
    // rexomp 0.x's default.
    assert_eq!(Look::from_config(None, None), (Look::default(), None));
    assert_eq!(Look::default().style, ButtonStyle::TwoTone);
    let (look, warning) = Look::from_config(Some("rounded"), Some(false));
    assert_eq!(
        look,
        Look {
            style: ButtonStyle::TwoTone,
            icons: false
        }
    );
    assert!(warning.is_some_and(|w| w.contains("\"rounded\"") && w.contains("notch")));
}

#[test]
fn the_demo_shows_every_design_in_every_state_and_marks_the_one_in_use() {
    let text = plain(&demo(true, Some(ButtonStyle::Notch)));
    for (i, style) in ButtonStyle::ALL.into_iter().enumerate() {
        assert!(
            text.contains(&format!("{} — {}:", i + 1, style.name())),
            "{text}"
        );
    }
    assert!(text.contains("notch: outline with a colored left notch holding the icon  ← in use"));
    assert!(text.contains("normal · hover · selected · pressed · disabled"));
}
