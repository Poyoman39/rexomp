use std::iter;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use super::{
    APPLYING, Action, CONTINUE, FINISH, IMAGE_CHOICES, IMAGES_ROW, INPUT_FOOTER, Mode, Preview,
    SETTINGS_BUTTONS, SPINNER, SPINNER_TICK_MS, STEPS, STYLE_ROW, Setting, SettingChoice, Step,
    TRACK_SEPARATOR, TRACK_TITLE, Wizard,
};
use crate::button::images::Images;
use crate::button::{self, ButtonStyle, Compact, Face, Look, State};
use crate::dashboard::{Dashboard, covers};
use crate::templates::PanelTemplate;
use crate::text::{Line, clean, fit, width};
use crate::theme::{BUTTON_KINDS, Theme};
use rexomp_config::COLOR_THEMES;

fn get_left_width(lines: &[(Option<usize>, Line)], area: Rect) -> u16 {
    u16::try_from(
        lines
            .iter()
            .map(|(_, line)| line.width())
            .max()
            .unwrap_or(0),
    )
    .unwrap_or(u16::MAX)
    .clamp(24, 40)
    .min(area.width)
}

fn split_bar(area: Rect) -> (Rect, Rect) {
    let height = button::HEIGHT.min(area.height);
    (
        Rect {
            height: area.height.saturating_sub(button::HEIGHT + 1),
            ..area
        },
        Rect {
            y: area.bottom() - height,
            height,
            ..area
        },
    )
}

fn to_radio(row: usize, cursor: usize, chosen: bool, name: &str) -> (Option<usize>, Line) {
    (
        Some(row),
        Line {
            spans: vec![
                to_marker(row == cursor),
                (
                    format!("{} {name}", if chosen { "●" } else { "○" }),
                    Style::default(),
                ),
            ],
        },
    )
}

fn to_heading(text: &str) -> (Option<usize>, Line) {
    (
        None,
        Line {
            spans: vec![(text.to_owned(), Theme::dim())],
        },
    )
}

const FONT: [(char, [&str; 3]); 18] = [
    ('A', ["▄▀▄", "█▀█", "▀ ▀"]),
    ('B', ["█▀▄", "█▀▄", "▀▀ "]),
    ('C', ["█▀▀", "█  ", "▀▀▀"]),
    ('D', ["█▀▄", "█ █", "▀▀ "]),
    ('E', ["█▀▀", "█▀ ", "▀▀▀"]),
    ('G', ["█▀▀", "█ █", "▀▀▀"]),
    ('H', ["█ █", "█▀█", "▀ ▀"]),
    ('I', ["▀█▀", " █ ", "▀▀▀"]),
    ('L', ["█  ", "█  ", "▀▀▀"]),
    ('M', ["█▄ ▄█", "█ ▀ █", "▀   ▀"]),
    ('N', ["█▄ █", "█ ▀█", "▀  ▀"]),
    ('O', ["█▀█", "█ █", "▀▀▀"]),
    ('R', ["█▀▄", "█▀▄", "▀ ▀"]),
    ('S', ["█▀▀", "▀▀█", "▀▀▀"]),
    ('T', ["▀█▀", " █ ", " ▀ "]),
    ('W', ["█   █", "█▄▀▄█", "▀   ▀"]),
    ('\'', ["█", " ", " "]),
    (' ', ["  ", "  ", "  "]),
];

fn build_big_rows(text: &str) -> Vec<String> {
    let glyphs: Vec<&[&str; 3]> = text
        .chars()
        .filter_map(|letter| {
            FONT.iter()
                .find(|(glyph, _)| *glyph == letter)
                .map(|(_, rows)| rows)
        })
        .collect();
    (0..3)
        .map(|row| {
            glyphs
                .iter()
                .map(|rows| rows[row])
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect()
}

fn get_offset(cursor: usize, height: u16) -> usize {
    (cursor + 1).saturating_sub(usize::from(height))
}

fn to_columns(text: &str) -> u16 {
    u16::try_from(width(text)).unwrap_or(u16::MAX)
}

fn to_marker(selected: bool) -> (String, Style) {
    if selected {
        ("› ".to_owned(), Theme::key())
    } else {
        ("  ".to_owned(), Style::default())
    }
}

fn to_tag(index: usize, count: usize) -> Option<(String, Style)> {
    (count > 0).then(|| {
        if index < count {
            ("new ".to_owned(), Theme::get("accent"))
        } else {
            ("    ".to_owned(), Style::default())
        }
    })
}

const HELP_ROWS: u16 = 4;

impl Wizard {
    fn get_track_style(&self, index: usize, step: &Step) -> Style {
        if index == self.step {
            Theme::key()
        } else if self.has_done(step.name) {
            Theme::get("ok")
        } else if (step.rows)(self) == 0 {
            Theme::dim()
        } else {
            Style::default()
        }
    }

    fn get_title_texts(&self) -> [String; 2] {
        let current = &self.current;
        match &self.mode {
            Mode::FirstRun => [
                "WELCOME".to_owned(),
                format!("rexomp {current} · first-time setup"),
            ],
            Mode::Upgrade { seen } => [
                "WHAT'S NEW".to_owned(),
                format!("rexomp {seen} → {current}"),
            ],
            Mode::Rerun => [
                "ONBOARDING".to_owned(),
                format!("rexomp {current} · review your settings and templates"),
            ],
        }
    }

    fn draw_title(&self, area: Rect, buf: &mut Buffer) -> u16 {
        let [word, caption] = self.get_title_texts();
        let big = build_big_rows(&word);
        let fits = big
            .first()
            .is_some_and(|row| row.chars().count() < usize::from(area.width));
        let lines: Vec<String> = big
            .into_iter()
            .filter(|_| fits)
            .chain(iter::once(caption))
            .collect();
        let style = Theme::title().add_modifier(Modifier::BOLD);
        lines
            .iter()
            .zip(area.y..area.y + area.height)
            .for_each(|(text, y)| {
                Line {
                    spans: vec![(format!(" {text}"), style)],
                }
                .draw(buf, area.x, y, area.width, Style::default())
            });
        u16::try_from(lines.len()).unwrap_or(area.height)
    }

    pub(super) fn render(&mut self, screen: Rect, buf: &mut Buffer, now: u64) {
        let Some(step) = STEPS
            .get(self.step)
            .or_else(|| self.applying.as_ref().and(STEPS.last()))
        else {
            return;
        };
        self.apply_previewed_theme();
        let offset = self.draw_title(screen, buf) + 1;
        let area = Rect {
            y: screen.y + offset,
            height: screen.height.saturating_sub(offset),
            ..screen
        };
        let bottom = area.y + area.height;
        let track = Line {
            spans: iter::once((TRACK_TITLE.to_owned(), Theme::title()))
                .chain(STEPS.iter().enumerate().flat_map(|(index, each)| {
                    [
                        (TRACK_SEPARATOR.to_owned(), Theme::dim()),
                        (each.name.to_owned(), self.get_track_style(index, each)),
                    ]
                }))
                .collect(),
        };
        let crumbs = self.get_track_areas(area, track.width() <= usize::from(area.width));
        let heading = Line {
            spans: vec![(format!(" {}", step.title), Theme::title())],
        };
        let status = Line {
            spans: self
                .status
                .iter()
                .map(|result| match result {
                    Ok(text) => (format!(" {}", clean(text)), Theme::get("ok")),
                    Err(text) => (format!(" {}", clean(text)), Theme::get("error")),
                })
                .collect(),
        };
        let footer = self.get_footer(step, now);
        [(track, area.y), (heading, area.y + 2)]
            .into_iter()
            .chain([
                (status, bottom.saturating_sub(2)),
                (footer, bottom.saturating_sub(1)),
            ])
            .filter(|(_, y)| (area.y..bottom).contains(y))
            .for_each(|(line, y)| line.draw(buf, area.x, y, area.width, Style::default()));
        let body = Rect::new(
            area.x + 1,
            area.y + 4,
            area.width.saturating_sub(2),
            area.height.saturating_sub(7),
        );
        self.button_areas = crumbs;
        (step.draw)(self, body, buf, now);
        self.draw_continue(body, step, buf);
    }

    fn get_track_areas(&self, area: Rect, fits: bool) -> Vec<(Rect, Action)> {
        STEPS
            .iter()
            .enumerate()
            .scan(
                area.x.saturating_add(to_columns(TRACK_TITLE)),
                |x, (index, each)| {
                    let start = x.saturating_add(to_columns(TRACK_SEPARATOR));
                    *x = start.saturating_add(to_columns(each.name));
                    Some((index, each, Rect::new(start, area.y, *x - start, 1)))
                },
            )
            .filter(|(index, each, rect)| {
                *index != self.step
                    && (each.rows)(self) > 0
                    && area.height > 0
                    && (fits || rect.right() < area.right())
            })
            .map(|(index, _, rect)| (rect, Action::Show(index)))
            .collect()
    }

    fn get_footer(&self, step: &Step, now: u64) -> Line {
        let frame = usize::try_from(now / SPINNER_TICK_MS).unwrap_or(0) % SPINNER.len();
        Line {
            spans: if self.applying.is_some() {
                vec![
                    (format!(" {} ", SPINNER[frame]), Theme::key()),
                    (APPLYING.to_owned(), Theme::dim()),
                ]
            } else {
                vec![(
                    format!(
                        " {}",
                        self.input
                            .as_ref()
                            .map_or((step.footer)(self), |_| INPUT_FOOTER)
                    ),
                    Theme::dim(),
                )]
            },
        }
    }

    fn get_continue_label(&self) -> &'static str {
        if self.has_next() { CONTINUE } else { FINISH }
    }

    fn draw_continue(&mut self, body: Rect, step: &Step, buf: &mut Buffer) {
        let (_, bar) = split_bar(body);
        let label = self.get_continue_label();
        let face = Face {
            key: "Enter",
            label,
            kind: Theme::button_kind(if label == FINISH { "finish" } else { "start" })
                .unwrap_or(BUTTON_KINDS[0].1),
        };
        let selected = (step.continue_row)(self) == Some(self.cursor);
        let x = bar.right().saturating_sub(button::width(label));
        self.draw_button(bar, (x, bar.y), face, selected, Action::Continue, buf);
    }

    fn draw_button(
        &mut self,
        area: Rect,
        (x, y): (u16, u16),
        face: Face<'_>,
        selected: bool,
        action: Action,
        buf: &mut Buffer,
    ) -> u16 {
        let rect = Rect::new(x, y, button::width(face.label), button::HEIGHT);
        if area.intersection(rect) != rect {
            return x;
        }
        let state = State {
            hover: covers(rect, self.pointer),
            selected,
            ..State::default()
        };
        button::paint(
            buf,
            rect,
            &face,
            self.get_look(),
            button::Size::Full,
            state,
            self.images.as_mut(),
        );
        self.button_areas.push((rect, action));
        rect.right() + 1
    }

    fn draw_list(
        &mut self,
        lines: Vec<(Option<usize>, Line)>,
        area: Rect,
        buf: &mut Buffer,
    ) -> u16 {
        let at = lines
            .iter()
            .position(|(row, _)| *row == Some(self.cursor))
            .unwrap_or(lines.len().saturating_sub(1));
        let shown = lines.len().min(usize::from(area.height));
        lines
            .into_iter()
            .skip(get_offset(at, area.height))
            .take(usize::from(area.height))
            .zip(area.y..)
            .for_each(|((row, line), y)| {
                line.draw(buf, area.x, y, area.width, Style::default());
                if let Some(row) = row {
                    self.button_areas
                        .push((Rect::new(area.x, y, area.width, 1), Action::Row(row)));
                }
            });
        u16::try_from(shown).unwrap_or(area.height)
    }

    fn get_setting_line(&self, row: usize, index: usize, setting: &Setting, column: usize) -> Line {
        let selected = row == self.cursor;
        let value = match (
            self.input.as_ref().filter(|_| selected),
            &setting.current,
            &setting.detected,
        ) {
            (Some(text), _, _) => (format!("{text}▏"), Theme::key()),
            (None, Some(current), _) => (clean(current), Style::default()),
            (None, None, Some(detected)) => {
                (format!("{} (detected)", clean(detected)), Theme::dim())
            }
            (None, None, None) => ("unset".to_owned(), Theme::dim()),
        };
        let path_style = if selected {
            Theme::title()
        } else {
            Style::default()
        };
        Line {
            spans: iter::once(to_marker(selected))
                .chain(to_tag(index, self.new_setting_count))
                .chain([
                    (
                        format!("{}  ", fit(&setting.path, column, false)),
                        path_style,
                    ),
                    value,
                ])
                .chain(
                    setting
                        .warning
                        .as_ref()
                        .map(|warning| (format!("  {warning}"), Theme::warn())),
                )
                .collect(),
        }
    }

    pub(super) fn draw_settings(&mut self, body: Rect, buf: &mut Buffer, _now: u64) {
        let (area, bar) = split_bar(body);
        let shown = self.get_shown_settings();
        let column = shown
            .iter()
            .map(|(_, setting)| width(&setting.path))
            .max()
            .unwrap_or(0)
            .min(usize::from(area.width) / 2);
        let lines: Vec<(Option<usize>, Line)> = shown
            .iter()
            .enumerate()
            .map(|(row, (index, setting))| {
                (
                    Some(row),
                    self.get_setting_line(row, *index, setting, column),
                )
            })
            .collect();
        let selected = shown.get(self.cursor).map(|(index, _)| *index);
        let list = Rect {
            height: area.height.saturating_sub(HELP_ROWS),
            ..area
        };
        let rows = self.draw_list(lines, list, buf);
        let buttons = Rect {
            width: bar
                .width
                .saturating_sub(button::width(self.get_continue_label()) + 1),
            ..bar
        };
        let after = SETTINGS_BUTTONS
            .iter()
            .fold(buttons.x, |x, (key, label, action)| {
                let face = Face {
                    key,
                    label,
                    kind: Theme::button_kind("editor").unwrap_or(BUTTON_KINDS[0].1),
                };
                self.draw_button(buttons, (x, buttons.y), face, false, *action, buf)
            });
        let label = self
            .setup_labels
            .iter()
            .find(|label| button::width(label) <= buttons.right().saturating_sub(after))
            .or(self.setup_labels.last())
            .cloned()
            .unwrap_or_default();
        let face = Face {
            key: "i",
            label: &label,
            kind: Theme::button_kind("start").unwrap_or(BUTTON_KINDS[0].1),
        };
        self.draw_button(
            buttons,
            (after, buttons.y),
            face,
            false,
            Action::OpenSetup,
            buf,
        );
        let Some(setting) = selected.and_then(|index| self.settings.get(index)) else {
            return;
        };
        let values = match &setting.choice {
            SettingChoice::Enum(values) => Some(format!("values: {}", values.join(" · "))),
            SettingChoice::Text | SettingChoice::Bool => None,
        };
        iter::once(setting.description.as_str())
            .chain(values.as_deref())
            .zip(list.y + rows + 1..list.y + rows + HELP_ROWS)
            .for_each(|(text, y)| {
                Line {
                    spans: vec![(format!("  {text}"), Theme::dim())],
                }
                .draw(buf, area.x, y, area.width, Style::default());
            });
    }

    pub(super) fn draw_templates(&mut self, body: Rect, buf: &mut Buffer, now: u64) {
        let (area, _) = split_bar(body);
        let lines: Vec<(Option<usize>, Line)> = self
            .templates
            .iter()
            .zip(&self.picked)
            .enumerate()
            .map(|(index, (template, picked))| {
                (
                    Some(index),
                    Line {
                        spans: iter::once(to_marker(index == self.cursor))
                            .chain(to_tag(index, self.new_template_count))
                            .chain(iter::once((
                                format!("[{}] {}", if *picked { "x" } else { " " }, template.name),
                                Style::default(),
                            )))
                            .chain(
                                self.installed
                                    .iter()
                                    .any(|name| name == template.name)
                                    .then(|| ("  installed".to_owned(), Theme::dim())),
                            )
                            .collect(),
                    },
                )
            })
            .collect();
        let left = get_left_width(&lines, area);
        self.draw_list(
            lines,
            Rect {
                width: left,
                ..area
            },
            buf,
        );
        let template = self.templates.get(self.cursor).copied();
        let caption = template.map_or("", |template| template.description);
        if let Some(side) = Self::draw_side(area, left, caption, buf) {
            self.draw_preview(template, side, false, buf, now);
        }
    }

    pub(super) fn draw_theme(&mut self, body: Rect, buf: &mut Buffer, now: u64) {
        let (area, _) = split_bar(body);
        let lines: Vec<(Option<usize>, Line)> = iter::once(to_heading("Colors"))
            .chain(
                COLOR_THEMES
                    .iter()
                    .enumerate()
                    .map(|(row, name)| to_radio(row, self.cursor, row == self.preset, name)),
            )
            .chain(iter::once((None, Line::default())))
            .chain(iter::once(to_heading("Buttons")))
            .chain(ButtonStyle::ALL.iter().enumerate().map(|(index, style)| {
                to_radio(
                    STYLE_ROW + index,
                    self.cursor,
                    *style == self.look.style,
                    style.name(),
                )
            }))
            .chain(iter::once((None, Line::default())))
            .chain(iter::once(to_heading("Buttons as")))
            .chain(
                IMAGE_CHOICES
                    .iter()
                    .enumerate()
                    .map(|(index, (images, name))| {
                        to_radio(
                            IMAGES_ROW + index,
                            self.cursor,
                            *images == self.look.images,
                            name,
                        )
                    }),
            )
            .collect();
        let left = get_left_width(&lines, area);
        self.draw_list(
            lines,
            Rect {
                width: left,
                ..area
            },
            buf,
        );
        let template = self.get_theme_template();
        if let Some(side) = Self::draw_side(area, left, "Preview on sample data", buf) {
            self.draw_preview(template, side, true, buf, now);
        }
    }

    fn draw_side(area: Rect, left: u16, caption: &str, buf: &mut Buffer) -> Option<Rect> {
        let right = Rect::new(
            area.x + left + 2,
            area.y,
            area.width.saturating_sub(left + 2),
            area.height,
        );
        if right.width == 0 || right.height < 3 {
            return None;
        }
        Line {
            spans: vec![(caption.to_owned(), Theme::dim())],
        }
        .draw(buf, right.x, right.y, right.width, Style::default());
        Some(Rect {
            y: right.y + 2,
            height: right.height - 2,
            ..right
        })
    }

    fn draw_preview(
        &mut self,
        template: Option<&'static PanelTemplate>,
        area: Rect,
        sizes: bool,
        buf: &mut Buffer,
        now: u64,
    ) {
        let panel = Rect {
            height: area.height.saturating_sub(if sizes { 2 } else { 0 }),
            ..area
        };
        let fresh = self.preview.as_ref().is_some_and(|preview| {
            template.is_some_and(|template| template.name == preview.name) && preview.area == panel
        });
        if !fresh {
            self.preview = template.map(|template| Preview {
                name: template.name,
                area: panel,
                dashboard: template
                    .build_preview(panel.width, panel.height, now)
                    .map_err(|errors| {
                        errors
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join("; ")
                    }),
            });
        }
        let pointer = self.pointer;
        let look = self.get_look();
        match self.preview.as_mut().map(|preview| &mut preview.dashboard) {
            Some(Ok(dashboard)) => {
                dashboard.hover = pointer;
                dashboard.look = look;
                dashboard.images = self.images.take();
                dashboard.render(panel, buf, now);
                self.images = dashboard.images.take();
                if sizes {
                    Self::draw_sizes(dashboard, panel, area, look, self.images.as_mut(), buf);
                }
            }
            Some(Err(message)) => Line {
                spans: vec![(format!("preview failed: {message}"), Theme::get("error"))],
            }
            .draw(buf, area.x, area.y, area.width, Style::default()),
            None => {}
        }
    }

    fn draw_sizes(
        dashboard: &Dashboard,
        panel: Rect,
        area: Rect,
        look: Look,
        images: Option<&mut Images>,
        buf: &mut Buffer,
    ) {
        let faces: Vec<Face<'_>> = dashboard.get_bar_buttons().map(|(_, face)| face).collect();
        let Some(x) = dashboard.get_bar_buttons().map(|(rect, _)| rect.x).min() else {
            return;
        };
        let y = (panel.y..panel.bottom())
            .rev()
            .find(|y| {
                (panel.x..panel.right())
                    .any(|x| buf.cell((x, *y)).is_some_and(|cell| cell.symbol() != " "))
            })
            .map_or(panel.y, |y| y.saturating_add(2));
        if y >= area.bottom() {
            return;
        }
        let compact = Look {
            compact: Compact::Always,
            ..look
        };
        let placed = button::place(
            Rect::new(x, y, area.right().saturating_sub(x), 1),
            compact,
            &faces,
        );
        let start = placed
            .iter()
            .flatten()
            .map(|rect| rect.right())
            .max()
            .unwrap_or(x)
            .saturating_add(3);
        let icons = button::place_icons(
            Rect::new(start, y, area.right().saturating_sub(start), 1),
            faces.len(),
        );
        button::draw_separators(buf, compact, &placed);
        placed
            .iter()
            .map(|rect| (rect, button::Size::Compact))
            .zip(&faces)
            .chain(
                icons
                    .iter()
                    .map(|rect| (rect, button::Size::Icon))
                    .zip(&faces),
            )
            .filter_map(|((rect, size), face)| rect.map(|rect| (rect, size, face)))
            .fold(images, |mut images, (rect, size, face)| {
                button::paint(
                    buf,
                    rect,
                    face,
                    compact,
                    size,
                    State::default(),
                    images.as_deref_mut(),
                );
                images
            });
    }
}
