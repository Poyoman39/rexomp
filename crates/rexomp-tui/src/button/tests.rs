use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use super::{
    ButtonStyle, Compact, Face, HEIGHT, ICON_WIDTH, Look, Size, State, align_right, demo, draw,
    draw_separators, flow, get_bar_height, get_icon_bar_height, place, place_icons, settle,
};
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
    draw(
        &mut buf,
        area,
        &face,
        Look {
            style,
            icons,
            ..Look::default()
        },
        Size::Full,
        state,
    );
    buf
}

#[test]
fn every_design_puts_its_icon_label_and_key_where_the_sheet_shows() {
    let cases = [
        (
            ButtonStyle::LeftBar,
            true,
            "▗────────────────╮\n▐ \u{f408}   Open PR p  │\n▝────────────────╯\n",
        ),
        (
            ButtonStyle::LeftBar,
            false,
            "▗────────────────╮\n▐ p    Open PR   │\n▝────────────────╯\n",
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
        Size::Full,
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
                Look {
                    style,
                    ..Look::default()
                },
                Size::Full,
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
fn a_wrapping_bar_keeps_every_line_left_aligned_with_one_column_gaps() {
    assert_eq!(
        flow(Rect::new(2, 5, 80, 6), &[18; 6], HEIGHT, 1),
        [
            Rect::new(2, 5, 18, 3),
            Rect::new(21, 5, 18, 3),
            Rect::new(40, 5, 18, 3),
            Rect::new(59, 5, 18, 3),
            Rect::new(2, 8, 18, 3),
            Rect::new(21, 8, 18, 3),
        ]
        .map(Some)
    );
    assert_eq!(
        flow(Rect::new(0, 0, 30, 6), &[12, 12, 12, 17], HEIGHT, 1),
        [
            Rect::new(0, 0, 12, 3),
            Rect::new(13, 0, 12, 3),
            Rect::new(0, 3, 12, 3),
            Rect::new(13, 3, 17, 3),
        ]
        .map(Some)
    );
}

#[test]
fn a_bar_on_one_line_keeps_natural_widths_and_one_wider_than_the_bar_is_left_out() {
    assert_eq!(
        flow(Rect::new(0, 0, 100, 3), &[18, 20], HEIGHT, 1),
        [Some(Rect::new(0, 0, 18, 3)), Some(Rect::new(19, 0, 20, 3))]
    );
    assert_eq!(flow(Rect::new(0, 0, 16, 3), &[18], HEIGHT, 1), [None]);
}

#[test]
fn a_right_aligned_wrapping_bar_ends_every_line_at_the_right_edge_with_one_column_gaps() {
    let area = Rect::new(0, 0, 30, 6);
    assert_eq!(
        align_right(area, &flow(area, &[12, 12, 12, 10], HEIGHT, 1)),
        [
            Rect::new(5, 0, 12, 3),
            Rect::new(18, 0, 12, 3),
            Rect::new(7, 3, 12, 3),
            Rect::new(20, 3, 10, 3),
        ]
        .map(Some)
    );
}

#[test]
fn an_icon_bar_wraps_three_column_buttons_one_column_apart_without_dots() {
    let placed = place_icons(Rect::new(0, 0, 11, 1), 5);
    assert_eq!(
        placed,
        [
            Some(Rect::new(0, 0, 3, 1)),
            Some(Rect::new(4, 0, 3, 1)),
            Some(Rect::new(8, 0, 3, 1)),
            None,
            None,
        ]
    );
    assert_eq!(get_icon_bar_height(13, 5), 4);
    let mut buf = Buffer::empty(Rect::new(0, 0, 11, 1));
    let look = Look {
        style: ButtonStyle::LeftBar,
        compact: Compact::Always,
        images: false,
        ..Look::default()
    };
    draw_separators(&mut buf, look, &placed);
    assert!(buf.content.iter().all(|cell| cell.symbol() == " "));
}

fn faces() -> [Face<'static>; 2] {
    let kind = Theme::button_kind("pr").unwrap();
    [
        Face {
            key: "p",
            label: "Open PR",
            kind,
        },
        Face {
            key: "w",
            label: "Wrap",
            kind,
        },
    ]
}

#[test]
fn auto_stays_full_size_while_one_line_fits_and_turns_compact_otherwise() {
    let faces = faces();
    let look = Look::default();
    assert_eq!(
        place(Rect::new(0, 0, 26, 3), look, &faces),
        [Some(Rect::new(0, 0, 14, 3)), Some(Rect::new(15, 0, 11, 3))]
    );
    assert_eq!(
        place(Rect::new(0, 0, 25, 2), look, &faces),
        [Some(Rect::new(0, 0, 14, 1)), Some(Rect::new(0, 1, 11, 1))]
    );
    assert_eq!(get_bar_height(28, look, &faces), 5);
    assert_eq!(get_bar_height(27, look, &faces), 4);
    let settled = settle(look, 27, &faces);
    assert_eq!(settled.compact, Compact::Always);
    assert_eq!(get_bar_height(27, settled, &faces[..1]), 3);
    let never = Look {
        compact: Compact::Never,
        ..look
    };
    assert_eq!(get_bar_height(27, never, &faces), 8);
    let always = Look {
        compact: Compact::Always,
        ..look
    };
    assert_eq!(get_bar_height(100, always, &faces), 3);
}

#[test]
fn plain_compact_buttons_show_icon_key_and_label_with_a_dim_dot_between() {
    let faces = faces();
    [
        (true, "\u{f408} p Open PR · \u{f408} w Wrap\n", 11),
        (false, "p Open PR · w Wrap\n", 9),
    ]
    .into_iter()
    .for_each(|(icons, expected, first)| {
        let look = Look {
            style: ButtonStyle::LeftBar,
            icons,
            compact: Compact::Always,
            images: false,
        };
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 1));
        let placed = place(buf.area, look, &faces);
        assert_eq!(placed[0], Some(Rect::new(0, 0, first, 1)));
        assert_eq!(placed[1].map(|rect| rect.x), Some(first + 3));
        draw_separators(&mut buf, look, &placed);
        faces
            .iter()
            .zip(placed.iter().flatten())
            .for_each(|(face, &rect)| {
                draw(&mut buf, rect, face, look, Size::Compact, State::default());
            });
        assert_eq!(plain(&buf), expected);
        assert!(buf.content.iter().all(|cell| cell.bg == Color::Reset));
    });
}

#[test]
fn a_compact_two_tone_button_is_its_full_size_middle_row() {
    let full = button(ButtonStyle::TwoTone, true, State::named("hover"));
    let mut compact = Buffer::empty(Rect::new(0, 0, 18, 1));
    let face = Face {
        key: "p",
        label: "Open PR",
        kind: Theme::button_kind("pr").unwrap(),
    };
    let area = compact.area;
    draw(
        &mut compact,
        area,
        &face,
        Look::default(),
        Size::Compact,
        State::named("hover"),
    );
    assert!((0..18).all(|x| compact[(x, 0)] == full[(x, 1)]));
}

#[test]
fn an_icon_button_draws_its_glyph_alone_in_its_three_cells_with_bare_edges() {
    let face = faces()[0];
    ButtonStyle::ALL.iter().for_each(|&style| {
        [true, false].iter().for_each(|&icons| {
            State::NAMES.iter().for_each(|name| {
                let look = Look {
                    style,
                    icons,
                    ..Look::default()
                };
                let mut buf = Buffer::empty(Rect::new(0, 0, ICON_WIDTH + 2, 3));
                let area = Rect::new(1, 1, ICON_WIDTH, 1);
                draw(&mut buf, area, &face, look, Size::Icon, State::named(name));
                let case = format!("{} icons={icons} {name}", style.name());
                assert_eq!(buf[(2, 1)].symbol(), face.glyph(look), "{case}");
                assert!(
                    [(1, 1), (3, 1)]
                        .iter()
                        .all(|&at| buf[at].bg == Color::Reset),
                    "{case} paints an edge"
                );
                let outside = Buffer::empty(buf.area);
                assert!(
                    buf.area
                        .positions()
                        .filter(|position| !area.contains(*position))
                        .all(|position| buf[position] == outside[position]),
                    "{case} draws outside its area"
                );
            });
        });
    });
}

#[test]
fn a_marker_button_keeps_the_label_width_and_puts_its_text_between_side_strokes() {
    let look = Look {
        style: ButtonStyle::Marker,
        compact: Compact::Always,
        images: false,
        ..Look::default()
    };
    assert_eq!(
        place(Rect::new(0, 0, 40, 1), look, &faces()),
        [Some(Rect::new(0, 0, 14, 1)), Some(Rect::new(15, 0, 11, 1))]
    );
    let full = plain(&button(ButtonStyle::Marker, true, State::default()));
    assert_eq!(
        full.lines().nth(1),
        Some("┃ \u{f408}   Open PR p  ┃"),
        "{full}"
    );
}

#[test]
fn outline_fills_with_its_kind_color_on_hover() {
    let color = super::shade(Theme::button_kind("pr").unwrap().rgb, 1.25);
    let hover = button(ButtonStyle::Outline, true, State::named("hover"));
    assert_eq!(hover[(8, 1)].bg, color);
    let normal = button(ButtonStyle::Outline, true, State::default());
    assert_eq!(normal[(0, 0)].fg, color);
    assert_eq!(normal[(8, 1)].bg, Color::Reset);
}

#[test]
fn a_left_bar_paints_its_bar_in_the_kind_color_and_disabled_buttons_dim_it() {
    let (red, green, blue) = Theme::button_kind("pr").unwrap().rgb;
    let color = Color::Rgb(red, green, blue);
    let normal = button(ButtonStyle::LeftBar, true, State::default());
    assert!(
        ["▗", "▐", "▝"]
            .into_iter()
            .zip(0..)
            .all(|(symbol, y)| normal[(0, y)].symbol() == symbol && normal[(0, y)].fg == color)
    );
    assert!(
        (0..3).all(|y| [0, 17].iter().all(|&x| normal[(x, y)].bg == Color::Reset)),
        "left-bar paints an edge background"
    );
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
        assert_eq!(
            Look::from_config(Some(style.name()), None, None, None)
                .0
                .style,
            style
        );
    }
    // rexomp 0.x's default.
    assert_eq!(
        Look::from_config(None, None, None, None),
        (
            Look {
                images: true,
                ..Look::default()
            },
            None
        )
    );
    assert_eq!(Look::default().style, ButtonStyle::TwoTone);
    let (look, warning) = Look::from_config(Some("rounded"), Some(false), None, None);
    assert_eq!(
        look,
        Look {
            style: ButtonStyle::TwoTone,
            icons: false,
            compact: Compact::Auto,
            images: true,
        }
    );
    assert!(warning.is_some_and(|w| w.contains("\"rounded\"") && w.contains("left-bar")));
}

#[test]
fn compact_comes_from_the_config_and_an_unknown_value_warns_and_falls_back_to_auto() {
    for compact in Compact::ALL {
        assert_eq!(
            Look::from_config(None, None, Some(compact.name()), None)
                .0
                .compact,
            compact
        );
    }
    assert_eq!(
        Look::from_config(None, None, Some("tiny"), None),
        (
            Look {
                images: true,
                ..Look::default()
            },
            Some(
                "unknown ui.button_compact \"tiny\": using auto (one of auto, always, never)"
                    .to_owned()
            )
        )
    );
}

#[test]
fn the_demo_shows_every_design_in_every_state_and_marks_the_one_in_use() {
    let text = plain(&demo(true, Some(ButtonStyle::LeftBar)));
    for (i, style) in ButtonStyle::ALL.into_iter().enumerate() {
        assert!(
            text.contains(&format!("{} — {}:", i + 1, style.name())),
            "{text}"
        );
    }
    assert!(
        text.contains(
            "left-bar: thin rounded outline with a colored bar on the left edge  ← in use"
        )
    );
    assert!(text.contains("normal · hover · selected · pressed · disabled"));
}

#[test]
fn white_ink_stays_readable_on_every_theme_kind_block() {
    let low_contrasts: Vec<String> = crate::theme::PRESETS
        .iter()
        .zip(rexomp_config::COLOR_THEMES)
        .flat_map(|(preset, theme)| {
            crate::theme::BUTTON_KINDS
                .iter()
                .flat_map(move |(kind, _)| {
                    let rgb = crate::theme::build_button_kind(preset, kind).unwrap().rgb;
                    crate::theme::get_drawn_blocks(rgb)
                        .into_iter()
                        .map(|block| crate::theme::get_contrast(super::WHITE_INK, block))
                        .filter(|ratio| *ratio < crate::theme::MIN_INK_CONTRAST)
                        .map(move |ratio| format!("{theme} {kind}: {ratio:.2}"))
                })
        })
        .collect();
    assert!(low_contrasts.is_empty(), "{low_contrasts:?}");
}
