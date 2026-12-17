use std::ops::Range;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Clear, Widget};
use serde_json::Value;

use crate::dashboard::{Request, covers};
use crate::data::{Record, SourceData};
use crate::def::Definition;
use crate::text::{self, Line};
use crate::theme::Theme;

const FOOTER: &str = "↑↓ move · Enter run · Esc close";
const CHROME: usize = 7;
const FIRST_ROW: u16 = 4;

#[derive(Clone, Debug)]
pub struct Dropdown {
    source: String,
    label: String,
    anchor: Rect,
    filter: String,
    selected: usize,
    area: Rect,
    rows: Vec<(Rect, usize)>,
}

pub enum Step {
    Stay,
    Close(Option<Request>),
}

struct Item<'a> {
    record: &'a Record,
    label: String,
    hit: Range<usize>,
}

impl Dropdown {
    pub fn new(source: &str, label: &str, anchor: Rect) -> Dropdown {
        Dropdown {
            source: source.to_owned(),
            label: text::clean(label),
            anchor,
            filter: String::new(),
            selected: 0,
            area: Rect::default(),
            rows: Vec::new(),
        }
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn anchor(&self) -> Rect {
        self.anchor
    }

    pub fn key(&mut self, key: &str, data: Option<&SourceData>) -> Step {
        let items = self.find_items(data);
        match key {
            "Esc" => Step::Close(None),
            "Enter" => items
                .get(self.selected)
                .and_then(|item| to_request(item.record))
                .map_or(Step::Stay, |request| Step::Close(Some(request))),
            "Up" => {
                self.selected = self.selected.saturating_sub(1);
                Step::Stay
            }
            "Down" => {
                self.selected = (self.selected + 1).min(items.len().saturating_sub(1));
                Step::Stay
            }
            "Backspace" => {
                self.filter.pop();
                self.selected = 0;
                Step::Stay
            }
            key if key.chars().count() == 1 => {
                self.filter.push_str(key);
                self.selected = 0;
                Step::Stay
            }
            _ => Step::Stay,
        }
    }

    pub fn is_click(&self, down: (u16, u16), up: (u16, u16)) -> bool {
        self.rows
            .iter()
            .any(|(area, _)| covers(*area, Some(down)) && covers(*area, Some(up)))
            || !covers(self.area, Some(down)) && !covers(self.area, Some(up))
    }

    pub fn click(&self, at: (u16, u16), data: Option<&SourceData>) -> Step {
        match self.rows.iter().find(|(area, _)| covers(*area, Some(at))) {
            Some((_, index)) => Step::Close(
                self.find_items(data)
                    .get(*index)
                    .and_then(|item| to_request(item.record)),
            ),
            None if covers(self.area, Some(at)) => Step::Stay,
            None => Step::Close(None),
        }
    }

    pub fn has_row_at(&self, at: Option<(u16, u16)>) -> bool {
        self.rows.iter().any(|(area, _)| covers(*area, at))
    }

    fn find_items<'a>(&self, data: Option<&'a SourceData>) -> Vec<Item<'a>> {
        data.map_or(&[][..], |d| &d.items)
            .iter()
            .filter_map(|record| {
                let label = text::clean(&to_label(record));
                find_match(&label, &self.filter).map(|hit| Item { record, label, hit })
            })
            .collect()
    }

    pub fn draw(&mut self, data: Option<&SourceData>, pane: Rect, icons: bool, buf: &mut Buffer) {
        let items = self.find_items(data);
        let records = data.map_or(&[][..], |d| &d.items);
        let plugin = Definition::plugin_of(&self.source).unwrap_or_default();
        let origin = data
            .and_then(|d| d.meta.get("file"))
            .and_then(Value::as_str)
            .map_or_else(
                || plugin.to_owned(),
                |file| format!("{plugin} · {}", text::clean(file)),
            );
        let widest = records
            .iter()
            .map(|record| text::width(&text::clean(&to_label(record))) + 2)
            .chain([
                text::width(&self.label) + 2 + text::width(&origin),
                text::width(FOOTER),
            ])
            .max()
            .unwrap_or(0);
        let width = u16::try_from(widest + 4)
            .unwrap_or(u16::MAX)
            .min(pane.width);
        let below = usize::from(pane.bottom().saturating_sub(self.anchor.bottom()));
        let shown = items.len().max(1).min(below.saturating_sub(CHROME)).max(1);
        let height = u16::try_from(CHROME + shown)
            .unwrap_or(u16::MAX)
            .min(pane.height);
        let x = self
            .anchor
            .x
            .min(pane.right().saturating_sub(width))
            .max(pane.x);
        let y = self
            .anchor
            .bottom()
            .min(pane.bottom().saturating_sub(height))
            .max(pane.y);
        let inner = usize::from(width).saturating_sub(2);
        let content = inner.saturating_sub(2);
        let accent = Theme::get("accent");
        let dim = Theme::dim();
        let selected = self.selected.min(items.len().saturating_sub(1));
        let first = (selected + 1).saturating_sub(shown);
        let border = |left: &str, right: &str, line: Style| {
            let mut out = Line::new();
            out.push(left, accent)
                .push("─".repeat(inner), line)
                .push(right, accent);
            out
        };
        let framed = |body: &Line, edges: (&str, &str), edge: Style| {
            let mut out = Line::new();
            out.push("│", accent).push(edges.0, edge);
            out.spans
                .extend(body.fit(content, false, Style::default()).spans);
            out.push(edges.1, edge).push("│", accent);
            out
        };
        let plain = |body: &Line| framed(body, (" ", " "), Style::default());
        let header = {
            let mut left = Line::new();
            left.push(self.label.clone(), accent.add_modifier(Modifier::BOLD));
            let mut right = Line::new();
            right.push(origin, dim);
            spread(&left, &right, content)
        };
        let prompt = {
            let mut left = Line::new();
            left.push("› ", accent)
                .push(self.filter.clone(), Style::default())
                .push("▏", accent);
            let mut right = Line::new();
            right.push(format!("{}/{}", items.len(), records.len()), dim);
            spread(&left, &right, content)
        };
        let gear = if icons { "\u{f013}" } else { "*" };
        let list: Vec<Line> = if items.is_empty() {
            let message = match data {
                Some(d) if !d.items.is_empty() => "No task matches".to_owned(),
                Some(SourceData {
                    error: Some(error), ..
                }) => text::clean(error),
                _ => "No tasks".to_owned(),
            };
            let mut body = Line::new();
            body.push(message, dim);
            vec![plain(&body)]
        } else {
            items
                .iter()
                .enumerate()
                .skip(first)
                .take(shown)
                .map(|(index, item)| {
                    let current = index == selected;
                    let (marker, marker_style, style) = if current {
                        ("▶", accent, accent.add_modifier(Modifier::BOLD))
                    } else {
                        (gear, dim, Style::default())
                    };
                    let mut body = Line::new();
                    body.push(format!("{marker} "), marker_style)
                        .push(&item.label[..item.hit.start], style)
                        .push(
                            &item.label[item.hit.clone()],
                            style.add_modifier(Modifier::BOLD),
                        )
                        .push(&item.label[item.hit.end..], style);
                    if current {
                        framed(&body, ("▏", "▕"), accent)
                    } else {
                        plain(&body)
                    }
                })
                .collect()
        };
        let mut footer = Line::new();
        footer.push(FOOTER, dim);
        let lines: Vec<Line> = [
            border("╭", "╮", accent),
            plain(&header),
            plain(&prompt),
            border("├", "┤", dim),
        ]
        .into_iter()
        .chain(list)
        .chain([
            border("├", "┤", dim),
            plain(&footer),
            border("╰", "╯", accent),
        ])
        .collect();
        self.area = Rect::new(x, y, width, height);
        Clear.render(self.area, buf);
        lines
            .iter()
            .zip(y..self.area.bottom())
            .for_each(|(line, row)| line.draw(buf, x, row, width, Style::default()));
        self.rows = (first..items.len())
            .take(shown)
            .zip(y + FIRST_ROW..self.area.bottom().saturating_sub(3))
            .map(|(index, row)| (Rect::new(x + 1, row, width.saturating_sub(2), 1), index))
            .collect();
    }
}

fn spread(left: &Line, right: &Line, width: usize) -> Line {
    let right_width = right.width().min(width.saturating_sub(2));
    let mut line = left.fit(
        width.saturating_sub(right_width + 1),
        false,
        Style::default(),
    );
    line.push(" ", Style::default());
    line.spans
        .extend(right.fit(right_width, true, Style::default()).spans);
    line
}

fn to_label(record: &Record) -> String {
    ["label", "command"]
        .iter()
        .find_map(|key| record.get(*key).and_then(Value::as_str))
        .unwrap_or_default()
        .to_owned()
}

fn to_request(record: &Record) -> Option<Request> {
    let run = record.get("run")?.as_str()?;
    Some(Request::Run {
        argv: vec!["sh".to_owned(), "-c".to_owned(), run.to_owned()],
        pane: true,
        zoom: false,
        label: Some(to_label(record)),
    })
}

fn find_match(label: &str, filter: &str) -> Option<Range<usize>> {
    let count = filter.chars().count();
    (0..=label.len())
        .filter(|start| label.is_char_boundary(*start))
        .find_map(|start| {
            let tail = &label[start..];
            let same = tail.chars().count() >= count
                && tail
                    .chars()
                    .zip(filter.chars())
                    .all(|(a, b)| a.to_lowercase().eq(b.to_lowercase()));
            same.then(|| start..start + tail.chars().take(count).map(char::len_utf8).sum::<usize>())
        })
}
