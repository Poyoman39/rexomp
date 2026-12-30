use std::sync::Arc;

use ratatui::style::{Modifier, Style};
use serde_json::Value;

use super::scope::PanelVars;
use super::{
    Bound, BuiltCard, BuiltIcon, Dashboard, Press, Request, Row, RowRef, to_title_line, wrap,
};
use crate::data::{Record, SourceData};
use crate::def::{Card, Column, Panel, Segment, StyleRule};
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
        let card = self
            .card()
            .filter(|_| !measure && width >= BuiltCard::MIN_WIDTH);
        for i in order {
            let (index, row) = records[i];
            if let Some(by) = &panel.group_by {
                let value = Format::text(row.get(by).unwrap_or(&Value::Null));
                if group.as_deref() != Some(value.as_str()) {
                    if !panel.group_rule {
                        let mut line = Line::new();
                        line.push(
                            value.clone(),
                            Theme::warn().add_modifier(ratatui::style::Modifier::BOLD),
                        );
                        rows.push(Row::heading(line));
                    } else if panel.groups.first() != Some(&value) {
                        let count = records
                            .iter()
                            .filter(|(_, row)| {
                                Format::text(row.get(by).unwrap_or(&Value::Null)) == value
                            })
                            .count();
                        rows.push(self.group_rule(&value, count, width));
                    }
                    group = Some(value);
                }
            }
            let line = Self::table_line(panel, row, &cells[i], &shown, &widths);
            rows.push(Row {
                line,
                bound: self.row_bound(panel, row, data, now, measure),
                keyed: true,
                heading: false,
                rule: false,
                record: source.clone().map(|source| RowRef { source, index }),
                icons: self.row_icons(panel, row, data, now, measure),
                window: None,
                card: card.map(|card| {
                    let width = usize::from(width - BuiltCard::TEXT - 1);
                    BuiltCard {
                        icon: Format::text(row.get(&card.icon).unwrap_or(&Value::Null)),
                        lines: [
                            self.card_title(card, row, data, now, width),
                            Self::card_details(card, panel, &cells[i], width),
                        ],
                    }
                }),
            });
        }
        (rows, labels, u16::try_from(need).unwrap_or(u16::MAX))
    }

    /// Between the same columns as the panel's title.
    fn group_rule(&self, group: &str, count: usize, width: u16) -> Row {
        let inset = u16::from(self.is_small()).min(width / 2);
        let mut line = Line::new();
        line.push(" ".repeat(usize::from(inset)), Style::default())
            .push(format!("{count} {group}"), Theme::dim());
        Self::push_rule(&mut line, width - inset);
        Row {
            rule: true,
            ..Row::heading(line)
        }
    }

    fn card_title(
        &self,
        card: &Card,
        row: &Record,
        data: &SourceData,
        now: u64,
        width: usize,
    ) -> Line {
        let vars = self.vars(Some(data), Some(row), now, 0);
        let line = |parts| Self::parts_line(parts, Style::default(), row, &vars);
        let (title, mark, right) = (line(&card.title), line(&card.mark), line(&card.right));
        let room = width.saturating_sub(right.width() + BuiltCard::GAP);
        let shown = title.width().min(room.saturating_sub(mark.width()));
        let mut left = title.fit(shown, false, Style::default());
        left.spans.extend(mark.spans);
        let mut line = left.fit(room, false, Style::default());
        line.push(" ".repeat(BuiltCard::GAP), Style::default());
        line.spans.extend(right.spans);
        line
    }

    /// The details with a value, without the first to drop while they do not fit; the last of
    /// those is cut instead.
    fn card_details(card: &Card, panel: &Panel, cells: &[Line], width: usize) -> Line {
        let mut details: Vec<(Option<u16>, String)> = card
            .details
            .iter()
            .filter_map(|field| panel.columns.iter().position(|c| c.field == *field))
            .map(|at| {
                let column = &panel.columns[at];
                let is_kept = card.keep.as_ref() == Some(&column.field);
                let drop = if is_kept { Some(u16::MAX) } else { column.drop };
                (drop, cells[at].plain())
            })
            .filter(|(_, text)| !matches!(text.as_str(), "" | "-"))
            .collect();
        let join = |details: &[(Option<u16>, String)]| {
            let texts: Vec<&str> = details.iter().map(|(_, text)| text.as_str()).collect();
            texts.join(" · ")
        };
        loop {
            let excess = text::width(&join(&details)).saturating_sub(width);
            let droppable = || (0..details.len()).filter(|&at| details[at].0.is_some());
            let Some(at) = droppable()
                .min_by_key(|&at| details[at].0)
                .filter(|_| excess > 0)
            else {
                break;
            };
            if droppable().count() == 1 {
                let last = &mut details[at].1;
                *last = text::cut(last, text::width(last).saturating_sub(excess));
                break;
            }
            details.remove(at);
        }
        let mut line = Line::new();
        line.push(join(&details), Theme::dim());
        line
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
        Self::parts_line(
            &column.parts,
            base,
            row,
            &self.vars(data, Some(row), now, 0),
        )
    }

    fn parts_line(parts: &[Segment], base: Style, row: &Record, vars: &PanelVars<'_>) -> Line {
        Line {
            spans: parts
                .iter()
                .map(|part| {
                    (
                        Template::render(&part.text, vars),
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
                    rule: false,
                    record: source.clone().map(|source| RowRef { source, index }),
                    icons: self.row_icons(panel, row, data, now, measure),
                    window: None,
                    card: None,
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

    /// Provider cards as soon as one record names its `provider`, else flat meters.
    pub(super) fn meters(records: &[&Record], width: u16, now: u64) -> Vec<Row> {
        if records
            .iter()
            .any(|row| Self::meter_text(row, "provider").is_some())
        {
            Self::meter_cards(records, width, now)
        } else {
            Self::flat_meters(records, width, now)
        }
    }

    fn meter_text<'a>(row: &'a Record, key: &str) -> Option<&'a str> {
        row.get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    }

    fn meter_pct(row: &Record) -> f64 {
        row.get("pct")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .clamp(0.0, 100.0)
    }

    /// Green under 50%, yellow under 80%, red above.
    fn meter_style(pct: f64) -> Style {
        Theme::get(if pct < 50.0 {
            "green"
        } else if pct < 80.0 {
            "yellow"
        } else {
            "red"
        })
    }

    /// The time left until `resets_at` (ms): `3d`, `6d12h`, `2h14m`, `45m`, `30s`; empty once past.
    pub(super) fn countdown(resets_at: Option<&Value>, now: u64) -> String {
        let Some(at) = resets_at
            .and_then(Value::as_f64)
            .filter(|at| *at > now as f64)
        else {
            return String::new();
        };
        let secs = (at as u64).saturating_sub(now) / 1000;
        match secs {
            86_400.. => match (secs / 86_400, secs % 86_400 / 3_600) {
                (d, 0) => format!("{d}d"),
                (d, h) => format!("{d}d{h}h"),
            },
            3_600.. => match (secs / 3_600, secs % 3_600 / 60) {
                (h, 0) => format!("{h}h"),
                (h, m) => format!("{h}h{m:02}m"),
            },
            60.. => format!("{}m", secs / 60),
            1.. => format!("{secs}s"),
            0 => String::new(),
        }
    }

    /// `/usage`-style cards, one per `card` (else `provider`) in input order: 1 to 3 columns
    /// of at least 24, 2 apart after a 1-column margin, a blank line between card rows.
    fn meter_cards(records: &[&Record], width: u16, now: u64) -> Vec<Row> {
        const MIN_CARD_W: usize = 24;
        const GAP: usize = 2;
        let mut cards: Vec<(&str, Vec<&Record>)> = Vec::new();
        for &row in records {
            let key = Self::meter_text(row, "card")
                .or_else(|| Self::meter_text(row, "provider"))
                .unwrap_or_default();
            match cards.iter_mut().find(|(card, _)| *card == key) {
                Some((_, rows)) => rows.push(row),
                None => cards.push((key, vec![row])),
            }
        }
        let avail = usize::from(width).saturating_sub(1);
        let max_cols = ((avail + GAP) / (MIN_CARD_W + GAP)).clamp(1, 3);
        let cols = max_cols.min(cards.len()).max(1);
        let card_w = avail.saturating_sub(GAP * (cols - 1)) / cols;
        let mut blocks: Vec<Vec<Line>> = cards
            .iter()
            .map(|(_, rows)| Self::meter_card(rows, card_w, now))
            .collect();
        let mut out = Vec::new();
        for (i, chunk) in blocks.chunks_mut(cols).enumerate() {
            if i > 0 {
                out.push(Row::plain(Line::new()));
            }
            let height = chunk.iter().map(Vec::len).max().unwrap_or(0);
            for y in 0..height {
                let mut line = Line::new();
                line.push(" ", Style::default());
                for (c, block) in chunk.iter_mut().enumerate() {
                    if c > 0 {
                        line.push(" ".repeat(GAP), Style::default());
                    }
                    match block.get_mut(y) {
                        Some(card_line) => line.spans.append(&mut card_line.spans),
                        None => {
                            line.push(" ".repeat(card_w), Style::default());
                        }
                    }
                }
                out.push(Row::plain(line));
            }
        }
        out
    }

    /// A card's lines, each exactly `card_w`: `✓`/`⚠`/`✗` and the provider, the account when
    /// given, then per limit its label and a `█` bar with the used % and the time to reset. Dim,
    /// without a figure, when its `status` is `unavailable`.
    fn meter_card(rows: &[&Record], card_w: usize, now: u64) -> Vec<Line> {
        let provider = rows
            .iter()
            .find_map(|row| Self::meter_text(row, "provider"))
            .unwrap_or_default();
        if rows
            .iter()
            .all(|row| Self::meter_text(row, "status") == Some("unavailable"))
        {
            return [
                format!("– {}", text::clean(provider)),
                "  unavailable".to_owned(),
            ]
            .into_iter()
            .map(|text| {
                let mut line = Line::new();
                line.push(text, Theme::dim());
                line.fit(card_w, false, Style::default())
            })
            .collect();
        }
        let bold = Style::default().add_modifier(Modifier::BOLD);
        let limits: Vec<(f64, String)> = rows
            .iter()
            .map(|row| {
                (
                    Self::meter_pct(row),
                    Self::countdown(row.get("resets_at"), now),
                )
            })
            .collect();
        let severity = rows
            .iter()
            .zip(&limits)
            .map(|(row, (pct, _))| {
                let by_status = match row.get("status").and_then(Value::as_str) {
                    Some("error") => 2,
                    Some("warning") => 1,
                    _ => 0,
                };
                let by_pct = if *pct >= 100.0 {
                    2
                } else if *pct >= 80.0 {
                    1
                } else {
                    0
                };
                by_status.max(by_pct)
            })
            .max()
            .unwrap_or(0);
        let (icon, color) = match severity {
            0 => ("✓", "green"),
            1 => ("⚠", "yellow"),
            _ => ("✗", "red"),
        };
        let mut header = Line::new();
        header
            .push(icon, Theme::get(color))
            .push(" ", Style::default())
            .push(text::clean(provider), bold);
        let mut lines = vec![header.fit(card_w, false, Style::default())];
        if let Some(account) = rows.iter().find_map(|row| Self::meter_text(row, "account")) {
            let mut line = Line::new();
            line.push(format!("  {}", text::clean(account)), Theme::dim());
            lines.push(line.fit(card_w, false, Style::default()));
        }
        let reset_w = limits
            .iter()
            .map(|(_, reset)| text::width(reset))
            .max()
            .unwrap_or(0);
        let tail = if reset_w > 0 { 6 + reset_w } else { 5 };
        let bar = card_w.saturating_sub(tail).max(1);
        for (row, (pct, reset)) in rows.iter().zip(limits) {
            let label = Format::text(row.get("label").unwrap_or(&Value::Null));
            let mut line = Line::new();
            line.push(text::clean(&label), Theme::dim());
            lines.push(line.fit(card_w, false, Style::default()));
            let style = Self::meter_style(pct);
            let filled = ((pct / 100.0) * bar as f64).round() as usize;
            let filled = if pct > 0.0 { filled.max(1) } else { filled }.min(bar);
            let mut line = Line::new();
            line.push("█".repeat(filled), style)
                .push("█".repeat(bar - filled), Theme::dim())
                .push(" ", Style::default())
                .push(
                    fit(&format!("{}%", pct.round() as i64), 4, true),
                    style.add_modifier(Modifier::BOLD),
                );
            if !reset.is_empty() {
                line.push(" ", Style::default()).push(reset, Theme::dim());
            }
            lines.push(line.fit(card_w, false, Style::default()));
        }
        lines
    }

    /// Claude meters: a `■` bar of `W − 35` (plus 13 without the reset column under 6),
    /// green under 50%, yellow under 80%, red above.
    /// Meter: ` label(12) bar pct(4) reset(12) `, the bar taking the rest.
    fn flat_meters(records: &[&Record], width: u16, now: u64) -> Vec<Row> {
        let mut bar = usize::from(width).saturating_sub(33);
        let with_reset = bar >= 6;
        if !with_reset {
            bar += 13;
        }
        let bar = bar.max(1);
        records
            .iter()
            .map(|row| {
                let pct = Self::meter_pct(row);
                let style = Self::meter_style(pct);
                let filled = ((pct / 100.0) * bar as f64).round() as usize;
                let label = Format::text(row.get("label").unwrap_or(&Value::Null));
                let mut line = Line::new();
                line.push(format!(" {} ", fit(&label, 12, false)), Style::default())
                    .push("■".repeat(filled), style)
                    .push("■".repeat(bar.saturating_sub(filled)), Theme::dim())
                    .push(" ", Style::default())
                    .push(
                        fit(&format!("{}%", pct.round() as i64), 4, true),
                        Style::default().add_modifier(Modifier::BOLD),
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
