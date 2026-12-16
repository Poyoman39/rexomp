use std::sync::Arc;

use ratatui::style::Style;
use serde_json::Value;

use super::{Bound, BuiltIcon, Dashboard, Press, Request, Row, RowRef, to_title_line, wrap};
use crate::data::{Record, SourceData};
use crate::def::{Column, Panel, StyleRule};
use crate::format::{Format, Template};
use crate::text::{self, Line, fit};
use crate::theme::{BUTTON_KINDS, ButtonKind, Theme};

impl Dashboard {
    pub(super) fn cell_style(rule: Option<&StyleRule>, row: &Record) -> Style {
        match rule {
            None => Style::default(),
            Some(StyleRule::Token(token)) => Theme::get(token),
            Some(StyleRule::By { by, map, default }) => {
                let value = Format::text(row.get(by).unwrap_or(&Value::Null));
                map.get(&value)
                    .or(default.as_ref())
                    .map_or_else(Style::default, |s| Theme::get(s))
            }
        }
    }

    fn cell(column: &Column, row: &Record, now: u64) -> String {
        let value = row.get(&column.field).cloned().unwrap_or(Value::Null);
        if column.format.as_deref() == Some("icon") && !column.icons.is_empty() {
            return column
                .icons
                .get(&Format::text(&value))
                .cloned()
                .unwrap_or_default();
        }
        match &column.format {
            Some(format) => Format::apply(format, &value, now),
            None => Format::text(&value),
        }
    }

    /// Column rules: fixed columns fit their content; flex columns share the rest up to
    /// their caps; under `protect`, columns are dropped by `drop` order.
    /// The panels of `sections`, one after the other: each one's title as a heading (icon,
    /// bold light magenta), its header, then its rows or its empty text; a blank line between.
    pub(super) fn sections(&self, panel: &Panel, width: u16, now: u64, measure: bool) -> Vec<Row> {
        let mut rows = Vec::new();
        for id in &panel.sections {
            let Some(sub) = self
                .build_at(id, width, now, true, measure)
                .filter(|b| !b.hidden)
            else {
                continue;
            };
            if !rows.is_empty() {
                rows.push(Row::heading(Line::new()));
            }
            let mut heading = Line::new();
            let section = self.def.panels.get(id);
            let heading_style = section
                .and_then(|p| p.title_style.as_deref())
                .map_or_else(Theme::section_title, Theme::get);
            let window = section.and_then(|p| self.get_section_window(id, p, &sub, now));
            heading.spans.extend(
                to_title_line(&sub.title_parts, heading_style)
                    .spans
                    .into_iter()
                    .zip(&sub.title_parts)
                    .filter(|(_, (_, _, _, chip))| chip.is_none())
                    .map(|(span, _)| span),
            );
            let icons: Vec<BuiltIcon> = sub
                .buttons
                .into_iter()
                .filter(|b| b.enabled)
                .filter_map(|b| match b.press {
                    Press::Fire(bound) => Some(BuiltIcon {
                        key: b.key,
                        label: if bound.request == Request::StartFilter {
                            self.get_filter_field().unwrap_or(b.label)
                        } else {
                            b.label
                        },
                        kind: b.kind,
                        bound,
                    }),
                    Press::Open(_) => None,
                })
                .chain(section.and_then(|p| p.filter.as_ref()).map(|_| BuiltIcon {
                    key: String::new(),
                    label: String::new(),
                    kind: ButtonKind {
                        icon: if self.filters_off.contains(id) {
                            '\u{f06e}'
                        } else {
                            '\u{f070}'
                        },
                        rgb: (88, 88, 96),
                    },
                    bound: Bound {
                        request: Request::ToggleFilter(id.clone()),
                        confirm: None,
                    },
                }))
                .collect();
            if icons.first().is_some_and(|i| i.label.is_empty()) {
                heading.push(" ", Style::default());
            }
            rows.push(Row {
                icons,
                ..Row::heading(heading)
            });
            for line in sub.header.iter().chain(sub.labels.iter()) {
                rows.push(Row::heading(line.clone()));
            }
            if sub.rows.is_empty() {
                rows.extend(
                    sub.empty
                        .iter()
                        .filter(|text| !text.is_empty())
                        .map(|text| {
                            let mut line = Line::new();
                            line.push(text.clone(), Theme::dim());
                            Row::heading(line)
                        }),
                );
            }
            rows.extend(sub.rows.into_iter().map(|row| Row {
                keyed: false,
                window: window.clone(),
                ..row
            }));
        }
        rows
    }

    /// The letter of `row_keys = "<letter>"` (`d` → d1-d9).
    pub(crate) fn key_letter(row_keys: &str) -> Option<char> {
        let mut chars = row_keys.chars();
        chars
            .next()
            .filter(|c| c.is_ascii_lowercase() && chars.next().is_none())
    }

    pub(super) fn labels_style() -> Style {
        Theme::dim().add_modifier(ratatui::style::Modifier::UNDERLINED)
    }

    /// The rows, the column labels at the same widths, and the width that shows every row's
    /// content-sized columns whole plus each `hide_below` column at its threshold.
    pub(super) fn table(
        &self,
        panel: &Panel,
        records: &[(usize, &Record)],
        width: u16,
        now: u64,
        measure: bool,
    ) -> (Vec<Row>, Line, u16) {
        let data = self.panel_data(panel);
        let cells: Vec<Vec<Line>> = records
            .iter()
            .map(|(_, row)| {
                panel
                    .columns
                    .iter()
                    .map(|c| self.cell_line(c, row, data, now))
                    .collect()
            })
            .collect();
        let natural: Vec<usize> = (0..panel.columns.len())
            .map(|i| cells.iter().map(|row| row[i].width()).max().unwrap_or(0))
            .collect();
        let (shown, widths) = Self::shown_columns(panel, &natural, width);
        let (labels, need) = Self::column_labels(panel, &natural, &shown, &widths);
        let mut rows = Vec::new();
        let mut group: Option<String> = None;
        let mut order: Vec<usize> = (0..records.len()).collect();
        if let Some(by) = &panel.group_by {
            let rank = |row: &Record| {
                let value = Format::text(row.get(by).unwrap_or(&Value::Null));
                panel
                    .groups
                    .iter()
                    .position(|g| *g == value)
                    .unwrap_or(panel.groups.len())
            };
            order.sort_by_key(|i| rank(records[*i].1));
        }
        let none = SourceData::default();
        let data = data.unwrap_or(&none);
        let source = Self::row_source(panel, measure);
        for i in order {
            let (index, row) = records[i];
            if let Some(by) = &panel.group_by {
                let value = Format::text(row.get(by).unwrap_or(&Value::Null));
                if group.as_deref() != Some(value.as_str()) {
                    let mut line = Line::new();
                    line.push(
                        value.clone(),
                        Theme::warn().add_modifier(ratatui::style::Modifier::BOLD),
                    );
                    rows.push(Row::heading(line));
                    group = Some(value);
                }
            }
            let line = Self::table_line(panel, row, &cells[i], &shown, &widths);
            rows.push(Row {
                line,
                bound: self.row_bound(panel, row, data, now, measure),
                keyed: true,
                heading: false,
                record: source.clone().map(|source| RowRef { source, index }),
                icons: self.row_icons(panel, row, data, now, measure),
                window: None,
            });
        }
        (rows, labels, u16::try_from(need).unwrap_or(u16::MAX))
    }

    fn shown_columns(panel: &Panel, natural: &[usize], width: u16) -> (Vec<bool>, Vec<usize>) {
        let mut shown: Vec<bool> = vec![true; panel.columns.len()];
        let widths = loop {
            let widths = Self::column_widths(&panel.columns, natural, &shown, usize::from(width));
            let squeezed = panel.columns.iter().enumerate().any(|(i, c)| {
                shown[i]
                    && c.protect
                        .is_some_and(|p| widths[i] < usize::from(p).min(natural[i]))
            });
            let droppable = panel
                .columns
                .iter()
                .enumerate()
                .filter(|(i, c)| shown[*i] && c.drop.is_some())
                .min_by_key(|(_, c)| c.drop);
            match (squeezed, droppable) {
                (true, Some((i, _))) => shown[i] = false,
                _ => break widths,
            }
        };
        (shown, widths)
    }

    fn column_labels(
        panel: &Panel,
        natural: &[usize],
        shown: &[bool],
        widths: &[usize],
    ) -> (Line, usize) {
        let mut labels = Line::new();
        let mut need = 0usize;
        for (c, column) in panel.columns.iter().enumerate() {
            if !shown[c] || widths[c] == 0 {
                continue;
            }
            if labels.width() > 0 || need > 0 {
                labels.push(" ", Self::labels_style());
                need += 1;
            }
            let label = column.label.as_deref().unwrap_or(&column.field);
            let label = if column.format.as_deref() == Some("icon") {
                ""
            } else {
                label
            };
            let right = column.align.as_deref() == Some("right");
            labels.push(fit(label, widths[c], right), Self::labels_style());
            need += match (column.flex, column.hide_below) {
                (Some(_), Some(threshold)) => usize::from(threshold),
                (Some(_), None) => natural[c].max(usize::from(column.min.unwrap_or(0))),
                _ => widths[c],
            };
        }
        (labels, need)
    }

    fn table_line(
        panel: &Panel,
        row: &Record,
        cells: &[Line],
        shown: &[bool],
        widths: &[usize],
    ) -> Line {
        let mut line = Line::new();
        let mut first = true;
        for (c, column) in panel.columns.iter().enumerate() {
            if !shown[c] || widths[c] == 0 {
                continue;
            }
            if !first {
                line.push(" ", Style::default());
            }
            first = false;
            let right = column.align.as_deref() == Some("right");
            line.spans.extend(
                cells[c]
                    .fit(
                        widths[c],
                        right,
                        Self::cell_style(column.style.as_ref(), row),
                    )
                    .spans,
            );
        }
        line
    }

    /// The first row action that holds, bound to the row; none while measuring.
    fn row_bound(
        &self,
        panel: &Panel,
        row: &Record,
        data: &SourceData,
        now: u64,
        measure: bool,
    ) -> Option<Bound> {
        if measure {
            return None;
        }
        panel
            .row_action
            .iter()
            .find(|spec| self.holds(spec, Some(row), data, now))
            .and_then(|spec| self.bind(spec, Some(row), data, panel.source.as_ref(), now))
    }

    fn row_icons(
        &self,
        panel: &Panel,
        row: &Record,
        data: &SourceData,
        now: u64,
        measure: bool,
    ) -> Vec<BuiltIcon> {
        panel
            .row_icons
            .iter()
            .filter(|_| !measure)
            .filter_map(|icon| {
                self.bind(&icon.spec(), Some(row), data, panel.source.as_ref(), now)
                    .map(|bound| BuiltIcon {
                        key: icon.key.clone(),
                        label: icon
                            .label
                            .as_ref()
                            .map(|label| {
                                Template::render(label, &self.vars(Some(data), Some(row), now, 0))
                            })
                            .unwrap_or_default(),
                        kind: icon
                            .kind
                            .as_deref()
                            .and_then(Theme::button_kind)
                            .unwrap_or(BUTTON_KINDS[0].1),
                        bound,
                    })
            })
            .collect()
    }

    /// The source rows point into, unless measuring.
    fn row_source(panel: &Panel, measure: bool) -> Option<Arc<str>> {
        panel.source.as_deref().filter(|_| !measure).map(Arc::from)
    }

    fn cell_line(
        &self,
        column: &Column,
        row: &Record,
        data: Option<&SourceData>,
        now: u64,
    ) -> Line {
        let base = Self::cell_style(column.style.as_ref(), row);
        if column.parts.is_empty() {
            let mut line = Line::new();
            line.push(Self::cell(column, row, now), base);
            return line;
        }
        let vars = self.vars(data, Some(row), now, 0);
        Line {
            spans: column
                .parts
                .iter()
                .map(|part| {
                    (
                        Template::render(&part.text, &vars),
                        part.style
                            .as_ref()
                            .map_or(base, |rule| base.patch(Self::cell_style(Some(rule), row))),
                    )
                })
                .filter(|(text, _)| !text.is_empty())
                .collect(),
        }
    }

    fn column_widths(
        columns: &[Column],
        natural: &[usize],
        shown: &[bool],
        width: usize,
    ) -> Vec<usize> {
        let mut widths = vec![0usize; columns.len()];
        let visible: Vec<usize> = (0..columns.len()).filter(|i| shown[*i]).collect();
        // A row ends with a blank column unless a flex column runs to the border.
        let trailing = usize::from(visible.last().is_some_and(|i| columns[*i].flex.is_none()));
        let gaps = visible.len().saturating_sub(1);
        let mut used = gaps + trailing;
        for &i in &visible {
            let c = &columns[i];
            if c.flex.is_none() {
                let w = c.width.map_or_else(
                    || natural[i].max(usize::from(c.min.unwrap_or(0))),
                    usize::from,
                );
                widths[i] = w;
                used += w;
            }
        }
        let mut left = width.saturating_sub(used);
        for &i in &visible {
            let c = &columns[i];
            if c.flex.is_none() {
                continue;
            }
            let cap = match &c.max {
                Some(toml::Value::String(s)) if s == "content" => natural[i],
                Some(toml::Value::Integer(n)) => usize::try_from(*n).unwrap_or(0),
                _ => left,
            };
            let w = cap.min(left).max(usize::from(c.min.unwrap_or(0)).min(left));
            if c.hide_below.is_some_and(|h| w < usize::from(h)) {
                // The column and its gap go.
                left += 1;
                continue;
            }
            widths[i] = w;
            left -= w;
        }
        widths
    }

    pub(super) fn list(
        &self,
        panel: &Panel,
        records: &[(usize, &Record)],
        data: &SourceData,
        now: u64,
        width: u16,
        measure: bool,
    ) -> Vec<Row> {
        let template = panel.line.as_deref().unwrap_or("{value}");
        let source = Self::row_source(panel, measure);
        records
            .iter()
            .map(|&(index, row)| {
                let vars = self.vars(Some(data), Some(row), now, width);
                let mut line = Line::new();
                line.push(
                    Template::render(template, &vars),
                    Self::cell_style(panel.style.as_ref(), row),
                );
                let bound = self.row_bound(panel, row, data, now, measure);
                Row {
                    keyed: bound.is_some(),
                    line,
                    bound,
                    heading: false,
                    record: source.clone().map(|source| RowRef { source, index }),
                    icons: self.row_icons(panel, row, data, now, measure),
                    window: None,
                }
            })
            .collect()
    }

    pub(super) fn kv(panel: &Panel, records: &[&Record], data: &SourceData, now: u64) -> Vec<Row> {
        let pairs: Vec<(String, String, Style)> = if records.is_empty() {
            data.meta
                .iter()
                .map(|(k, v)| (k.clone(), Format::text(v), Style::default()))
                .collect()
        } else {
            records
                .iter()
                .map(|row| {
                    let value = row.get("value").cloned().unwrap_or(Value::Null);
                    let shown = match row.get("format").and_then(Value::as_str) {
                        Some(format) => Format::apply(format, &value, now),
                        None => Format::text(&value),
                    };
                    (
                        Format::text(row.get("key").unwrap_or(&Value::Null)),
                        shown,
                        Self::cell_style(panel.style.as_ref(), row),
                    )
                })
                .collect()
        };
        let key_width = pairs
            .iter()
            .map(|(k, _, _)| text::width(k))
            .max()
            .unwrap_or(0);
        pairs
            .into_iter()
            .map(|(key, value, style)| {
                let mut line = Line::new();
                line.push(fit(&key, key_width, false), Theme::dim())
                    .push("  ", Style::default())
                    .push(value, style);
                Row::plain(line)
            })
            .collect()
    }

    /// Claude meters: a `■` bar of `W − 35` (plus 13 without the reset column under 6),
    /// green under 50%, yellow under 80%, red above.
    /// Meter: ` label(12) bar pct(4) reset(12) `, the bar taking the rest.
    pub(super) fn meters(records: &[&Record], width: u16, now: u64) -> Vec<Row> {
        let mut bar = usize::from(width).saturating_sub(33);
        let with_reset = bar >= 6;
        if !with_reset {
            bar += 13;
        }
        let bar = bar.max(1);
        records
            .iter()
            .map(|row| {
                let pct = row
                    .get("pct")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
                    .clamp(0.0, 100.0);
                let style = Theme::get(if pct < 50.0 {
                    "green"
                } else if pct < 80.0 {
                    "yellow"
                } else {
                    "red"
                });
                let filled = ((pct / 100.0) * bar as f64).round() as usize;
                let label = Format::text(row.get("label").unwrap_or(&Value::Null));
                let mut line = Line::new();
                line.push(format!(" {} ", fit(&label, 12, false)), Style::default())
                    .push("■".repeat(filled), style)
                    .push("■".repeat(bar.saturating_sub(filled)), Theme::dim())
                    .push(" ", Style::default())
                    .push(
                        fit(&format!("{}%", pct.round() as i64), 4, true),
                        Style::default().add_modifier(ratatui::style::Modifier::BOLD),
                    )
                    .push(" ", Style::default());
                if with_reset {
                    let reset = row
                        .get("resets_at")
                        .filter(|v| !v.is_null())
                        .map(|r| Format::apply("reset", r, now))
                        .unwrap_or_default();
                    line.push(format!("{} ", fit(&reset, 12, false)), Theme::dim());
                }
                if let Some(extra) = row.get("text").filter(|v| !v.is_null()) {
                    line.push(format!("  {}", Format::text(extra)), Theme::dim());
                }
                Row::plain(line)
            })
            .collect()
    }

    pub(super) fn sparkline(panel: &Panel, records: &[&Record], width: u16) -> Vec<Row> {
        const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        let field = panel.field.as_deref().unwrap_or("value");
        let window = usize::from(panel.window.unwrap_or(width)).min(usize::from(width));
        let values: Vec<f64> = records
            .iter()
            .filter_map(|r| r.get(field).and_then(Value::as_f64))
            .collect();
        let values = &values[values.len().saturating_sub(window)..];
        let (min, max) = values
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
        let spark: String = values
            .iter()
            .map(|v| {
                let t = if max > min {
                    (v - min) / (max - min)
                } else {
                    0.5
                };
                BARS[((t * 7.0).round() as usize).min(7)]
            })
            .collect();
        if spark.is_empty() {
            return Vec::new();
        }
        let mut line = Line::new();
        line.push(spark, Theme::get("cyan"));
        vec![Row::plain(line)]
    }

    /// A markdown subset: headings bold, list items with `•`, `code` in accent; wrapped.
    pub(super) fn text(data: &SourceData, width: u16) -> Vec<Row> {
        let source = data
            .text
            .clone()
            .or_else(|| data.meta.get("text").map(Format::text))
            .unwrap_or_default();
        let mut rows = Vec::new();
        for raw in source.lines() {
            let raw = text::clean(raw);
            let (body, style) = if let Some(h) = raw.trim_start().strip_prefix('#') {
                (h.trim_start_matches('#').trim().to_owned(), Theme::title())
            } else if let Some(item) = raw
                .trim_start()
                .strip_prefix("- ")
                .or_else(|| raw.trim_start().strip_prefix("* "))
            {
                (format!("• {item}"), Style::default())
            } else {
                (raw.clone(), Style::default())
            };
            let body = body.replace("**", "");
            for chunk in wrap(&body, usize::from(width.max(1))) {
                let mut line = Line::new();
                for (i, part) in chunk.split('`').enumerate() {
                    line.push(
                        part.to_owned(),
                        if i % 2 == 1 { Theme::key() } else { style },
                    );
                }
                rows.push(Row::plain(line));
            }
        }
        rows
    }

    pub(super) fn log(panel: &Panel, records: &[&Record]) -> Vec<Row> {
        let keep = usize::from(panel.window.unwrap_or(200));
        records[records.len().saturating_sub(keep)..]
            .iter()
            .map(|row| {
                let text = Format::text(
                    row.get("line")
                        .or_else(|| row.get("value"))
                        .unwrap_or(&Value::Null),
                );
                let style = match &panel.highlight {
                    Some(h) if !h.is_empty() && text.contains(h.as_str()) => Theme::warn(),
                    _ => Style::default(),
                };
                let mut line = Line::new();
                line.push(text, style);
                Row::plain(line)
            })
            .collect()
    }

    pub(super) fn badges(panel: &Panel, records: &[&Record], width: u16) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut line = Line::new();
        for row in records {
            let label = format!(
                "[{}]",
                Format::text(row.get("label").unwrap_or(&Value::Null))
            );
            if line.width() + text::width(&label) + 1 > usize::from(width) && line.width() > 0 {
                rows.push(Row::plain(std::mem::take(&mut line)));
            }
            if line.width() > 0 {
                line.push(" ", Style::default());
            }
            line.push(label, Self::cell_style(panel.style.as_ref(), row));
        }
        if line.width() > 0 {
            rows.push(Row::plain(line));
        }
        rows
    }
}
