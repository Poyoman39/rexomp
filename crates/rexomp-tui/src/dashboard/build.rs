use std::sync::Arc;

use ratatui::layout::Rect;

use super::scope::PanelVars;
use super::{
    Bound, Built, BuiltButton, Dashboard, Press, Request, Row, SectionWindow, TitleButton,
    TitlePart, compare, contains_ignore_case, filled, to_title_line, unindexed, wrap,
};
use crate::button::{self, Compact, Face, Look};
use crate::data::{Record, SourceData};
use crate::def::{ActionSpec, ButtonItems, Node, Panel};
use crate::format::Template;
use crate::text::{self, Line};
use crate::theme::{BUTTON_KINDS, ButtonKind, Theme};

impl Dashboard {
    pub(super) fn panel_data(&self, panel: &Panel) -> Option<&SourceData> {
        let source = panel.source.as_deref()?;
        self.data.get(source)
    }

    /// One panel at `width`: its rows filtered, sorted, grouped and formatted.
    pub(super) fn build(&self, id: &str, width: u16, now: u64) -> Option<Built> {
        self.build_at(id, width, now, false, false)
    }

    /// `nested`: a section inside another panel, at that panel's inner width. `measure`: only
    /// the rows' text matters (for `need`), so rows get no action and the panel no buttons.
    pub(super) fn build_at(
        &self,
        id: &str,
        width: u16,
        now: u64,
        nested: bool,
        measure: bool,
    ) -> Option<Built> {
        let panel = self.def.panels.get(id)?;
        let (bare, frame) = self.frame_kind(panel, id, nested);
        let width = if frame {
            width.saturating_sub(2)
        } else {
            width
        };
        let data = self.panel_data(panel);
        let missing = panel.source.is_some()
            && data.is_none_or(|d| {
                d.items.is_empty() && d.meta.is_empty() && d.text.is_none() && d.error.is_some()
            });
        let empty_data = SourceData::default();
        let source = data.unwrap_or(&empty_data);
        let records = self.filtered_records(panel, id, source, now);
        let vars = self.vars(Some(source), None, now, width);
        let hidden = match panel.hide_when.as_deref() {
            Some("empty") => records.is_empty() && source.text.is_none(),
            Some("source_missing") => missing,
            Some("never") | None => false,
            Some(expr) => self.holds_expr(expr, &vars),
        };
        // A section's buttons and keys are not drawn: only its rows join the outer panel.
        let chrome = !measure && !nested;
        // The title starts where the buttons do.
        let inset = u16::from(self.is_small()).min(width / 2);
        let (title_text, title_parts, title) =
            self.title_line(panel, source, &vars, width - 2 * inset, chrome, now);
        let (header, footer) = Self::header_and_footer(panel, source, &vars);
        let row_keys = panel.row_keys.clone().unwrap_or_else(|| "none".to_owned());
        let number = panel.number_rows || row_keys == "digits";
        // A table keeps its columns aligned: lettered keys get their own column.
        let key_width = if number {
            3
        } else if Self::key_letter(&row_keys).is_some() && panel.widget == "table" {
            4
        } else {
            0
        };
        let content_width = width.saturating_sub(key_width);
        let mut labels = None;
        let mut need = 0;
        let rows = match panel.widget.as_str() {
            "table" => {
                let (rows, table_labels, natural) =
                    self.table_rows(panel, &records, content_width, key_width, now, measure);
                need = natural;
                labels = table_labels;
                rows
            }
            "list" => self.list(panel, &records, source, now, content_width, measure),
            "kv" => Self::kv(panel, &unindexed(&records), source, now),
            "meter" => Self::meters(&unindexed(&records), content_width, now),
            "sparkline" => Self::sparkline(panel, &unindexed(&records), content_width),
            "text" => Self::text(source, content_width),
            "log" => Self::log(panel, &unindexed(&records)),
            "badges" => Self::badges(panel, &unindexed(&records), content_width),
            "sections" => self.sections(panel, content_width, now, measure),
            _ => Vec::new(),
        };
        let rows = self.filter_rows(panel, rows, now);
        let title_keys = panel.title.keys();
        let title_actions = panel.title.actions();
        let keys = panel
            .keys
            .iter()
            .map(|(key, spec)| (key.as_str(), spec))
            .chain(
                title_keys
                    .into_iter()
                    .zip(title_actions)
                    .filter_map(|(key, spec)| key.zip(spec)),
            )
            .filter(|_| chrome)
            .filter_map(|(key, spec)| {
                self.bind(spec, None, source, panel.source.as_ref(), now)
                    .map(|bound| (key.to_owned(), bound))
            })
            .collect();
        let mut buttons = self.panel_buttons(panel, source, &vars, now, measure);
        if let Some(items) = panel.button_items.as_ref().filter(|_| chrome) {
            buttons.extend(self.item_buttons(items, panel, width, now));
        }
        let faces: Vec<Face<'_>> = buttons
            .iter()
            .filter(|b| b.enabled || b.row.is_some())
            .map(BuiltButton::face)
            .collect();
        let small = self.is_small();
        let flush = match &self.solo {
            Some(Node::Panel(solo)) => solo == id,
            Some(Node::Col { col, .. }) => {
                matches!(col.last(), Some(Node::Panel(last)) if last == id)
            }
            _ => small,
        };
        let look = match self.get_look() {
            look if small => Look {
                compact: Compact::Always,
                ..look
            },
            look => button::settle(look, width, &faces),
        };
        let narrow = self.look.compact == Compact::Auto
            && !small
            && !faces.is_empty()
            && !button::fits(width, look, &faces);
        let button_height = if narrow {
            button::get_icon_bar_height(width, faces.len())
        } else if small {
            button::get_bar_height(width, look, &faces[..faces.len().min(1)])
        } else {
            button::get_bar_height(width, look, &faces)
        }
        .saturating_sub(u16::from(flush) + u16::from(small));
        let max = Self::max_height(panel, rows.len(), button_height);
        Some(Built {
            id: id.to_owned(),
            title,
            title_text,
            title_parts,
            frame,
            bare,
            border: panel.border.as_deref().map(Theme::get),
            title_style: panel
                .title_style
                .as_deref()
                .map_or_else(Theme::panel_title, Theme::get),
            header,
            labels,
            hint: panel.hint.as_ref().map(|h| Template::render(h, &vars)),
            last: false,
            gap: 0,
            need,
            narrow,
            rows,
            footer,
            buttons,
            button_height,
            look,
            flush,
            lift: small,
            keys,
            row_keys,
            number,
            key_width,
            hidden,
            empty: Some(Template::render(&panel.empty, &vars))
                .filter(|text| !text.is_empty())
                .map_or_else(Vec::new, |text| {
                    wrap(&text, usize::from(width.saturating_sub(3)))
                }),
            overflow: panel.overflow.clone(),
            min: panel.height.min,
            max: max.saturating_add(
                u16::from(panel.header.is_some())
                    + u16::from(panel.header_row && panel.widget == "table")
                    + u16::from(frame || panel.footer.is_some()),
            ),
            priority: panel.height.priority,
            fill: panel.height.fill,
        })
    }

    fn frame_kind(&self, panel: &Panel, id: &str, nested: bool) -> (bool, bool) {
        let grouped = match &self.solo {
            Some(Node::Col { col, .. }) => col
                .iter()
                .any(|node| matches!(node, Node::Panel(member) if member == id)),
            _ => false,
        };
        let bare = nested
            || panel.frame.as_deref() == Some("none")
            || matches!(&self.solo, Some(Node::Panel(solo)) if solo == id);
        let frame = match panel.frame.as_deref() {
            Some("rounded") => true,
            Some(_) => false,
            None => self.framed(),
        } && !bare
            && !grouped;
        (bare, frame)
    }

    fn filtered_records<'s>(
        &self,
        panel: &Panel,
        id: &str,
        source: &'s SourceData,
        now: u64,
    ) -> Vec<(usize, &'s Record)> {
        let mut records: Vec<(usize, &Record)> = source.items.iter().enumerate().collect();
        if let Some(filter) = panel
            .filter
            .as_deref()
            .filter(|_| !self.filters_off.contains(id))
            .and_then(|f| self.expr(f))
        {
            records.retain(|(_, row)| {
                filter
                    .eval(&self.vars(Some(source), Some(row), now, 0))
                    .truthy()
            });
        }
        for key in panel.sort.iter().rev() {
            let desc = key.order.as_deref() == Some("desc");
            records.sort_by(|(_, a), (_, b)| {
                let ordering = compare(a.get(&key.field), b.get(&key.field));
                if desc { ordering.reverse() } else { ordering }
            });
        }
        records
    }

    fn title_line(
        &self,
        panel: &Panel,
        source: &SourceData,
        vars: &PanelVars<'_>,
        width: u16,
        clickable: bool,
        now: u64,
    ) -> (String, Vec<TitlePart>, Line) {
        let compact = Look {
            compact: Compact::Always,
            ..self.get_look()
        };
        let rendered: Vec<TitlePart> = panel
            .title
            .parts()
            .into_iter()
            .zip(panel.title.actions())
            .zip(panel.title.kinds())
            .zip(panel.title.keys())
            .map(|((((text, rule), action), kind), key)| {
                let chip = kind.map(|k| TitleButton {
                    kind: button_kind(Some(Template::render(k, vars))),
                    label: Template::render(text, vars),
                    key: key.unwrap_or_default().to_owned(),
                });
                let text = match &chip {
                    None => Template::render(text, vars),
                    Some(chip) if chip.label.is_empty() => {
                        " ".repeat(usize::from(button::ICON_WIDTH) + 1)
                    }
                    Some(chip) => {
                        let face = Face {
                            key: &chip.key,
                            label: &chip.label,
                            kind: chip.kind,
                        };
                        let width = button::place(Rect::new(0, 0, u16::MAX, 1), compact, &[face])
                            [0]
                        .map_or(0, |rect| rect.width);
                        " ".repeat(usize::from(width) + 1)
                    }
                };
                (text, rule, action, chip)
            })
            .filter(|(text, _, _, _)| !text.is_empty())
            .map(|(text, rule, action, chip)| {
                (
                    text,
                    rule.map(|r| Self::cell_style(Some(r), &source.meta)),
                    action
                        .filter(|_| clickable)
                        .and_then(|spec| self.bind(spec, None, source, panel.source.as_ref(), now)),
                    chip,
                )
            })
            .collect();
        let icon = panel
            .icon
            .as_ref()
            .filter(|_| self.look.icons && !rendered.is_empty())
            .map(|icon| (format!("{icon} "), None, None, None));
        let title_parts: Vec<TitlePart> = icon.into_iter().chain(rendered).collect();
        let title_text: String = title_parts
            .iter()
            .map(|(text, _, _, chip)| chip.as_ref().map_or(text.as_str(), |c| c.label.as_str()))
            .collect();
        let title = {
            let mut line = to_title_line(&title_parts, Theme::title());
            Self::push_rule(&mut line, width);
            line
        };
        (title_text, title_parts, title)
    }

    /// Fills `line` up to `width` with a dim rule.
    pub(super) fn push_rule(line: &mut Line, width: u16) {
        let rule = usize::from(width).saturating_sub(line.width() + 1);
        if rule > 0 {
            line.push(format!(" {}", "─".repeat(rule)), Theme::dim());
        }
    }

    fn header_and_footer(
        panel: &Panel,
        source: &SourceData,
        vars: &PanelVars<'_>,
    ) -> (Option<Line>, Option<Line>) {
        let template_line = |text: &str| {
            let mut line = Line::new();
            line.push(Template::render(text, vars), Theme::dim());
            line
        };
        let header = panel
            .header
            .as_deref()
            .map(template_line)
            .filter(|l| !l.plain().trim().is_empty());
        let mut footer = panel.footer.as_deref().map(template_line);
        // A buttons panel's source only gates its buttons; its failure is not worth a line.
        if let (Some(error), true, false) = (&source.error, source.stale, panel.widget == "buttons")
        {
            let mut line = footer.unwrap_or_default();
            if line.spans.is_empty() {
                line.push(format!("stale: {}", text::clean(error)), Theme::warn());
            }
            footer = Some(line);
        }
        (header, footer)
    }

    fn table_rows(
        &self,
        panel: &Panel,
        records: &[(usize, &Record)],
        content_width: u16,
        key_width: u16,
        now: u64,
        measure: bool,
    ) -> (Vec<Row>, Option<Line>, u16) {
        let mut labels = None;
        let (rows, header, natural) = self.table(panel, records, content_width, now, measure);
        if panel.header_row {
            let mut line = Line::new();
            if key_width > 0 {
                line.push(" ".repeat(usize::from(key_width)), Self::labels_style());
            }
            line.spans.extend(header.spans);
            labels = Some(line);
        }
        (rows, labels, natural)
    }

    fn filter_rows(&self, panel: &Panel, rows: Vec<Row>, now: u64) -> Vec<Row> {
        if panel.filterable && !self.filter.is_empty() {
            rows.into_iter()
                .filter(|row| {
                    row.heading
                        || contains_ignore_case(&row.line.plain(), &self.filter)
                        || self.is_kept(panel, row, now)
                })
                .collect()
        } else {
            rows
        }
    }

    fn panel_buttons(
        &self,
        panel: &Panel,
        source: &SourceData,
        vars: &PanelVars<'_>,
        now: u64,
        measure: bool,
    ) -> Vec<BuiltButton> {
        let holds = |expr: &str, vars: &PanelVars<'_>| self.holds_expr(&filled(expr, vars), vars);
        panel
            .buttons
            .iter()
            .filter(|_| !measure)
            .filter(|button| button.row || button.when.as_deref().is_none_or(|w| holds(w, vars)))
            .filter_map(|button| {
                let enabled =
                    !button.row && button.enabled.as_deref().is_none_or(|e| holds(e, vars));
                let press = match &button.source {
                    Some(id) => Some(Press::Open(id.clone())),
                    None => self
                        .bind(
                            &ActionSpec {
                                when: None,
                                ..button.spec()
                            },
                            None,
                            source,
                            panel.source.as_ref(),
                            now,
                        )
                        .map(Press::Fire),
                };
                press.map(|press| BuiltButton {
                    key: Template::render(&button.key, vars),
                    label: Template::render(&button.label, vars),
                    kind: button_kind(button.kind.as_ref().map(|k| Template::render(k, vars))),
                    press,
                    enabled,
                    row: button.row.then(|| button.clone()),
                })
            })
            .collect::<Vec<_>>()
    }

    fn item_buttons(
        &self,
        items: &ButtonItems,
        panel: &Panel,
        width: u16,
        now: u64,
    ) -> Vec<BuiltButton> {
        let mut buttons = Vec::new();
        let none = SourceData::default();
        let data = self.data.get(&items.source).unwrap_or(&none);
        let spec = items.spec();
        for row in &data.items {
            let vars = self.vars(Some(data), Some(row), now, width);
            if let Some(filter) = items.filter.as_deref()
                && !self.holds_expr(&filled(filter, &vars), &vars)
            {
                continue;
            }
            if let Some(bound) = self.bind(&spec, Some(row), data, panel.source.as_ref(), now) {
                buttons.push(BuiltButton {
                    key: Template::render(&items.key, &vars),
                    label: Template::render(&items.label, &vars),
                    kind: button_kind(items.kind.as_ref().map(|k| Template::render(k, &vars))),
                    press: Press::Fire(bound),
                    enabled: true,
                    row: None,
                });
            }
        }
        buttons
    }

    fn max_height(panel: &Panel, rows: usize, button_height: u16) -> u16 {
        match &panel.height.max {
            Some(toml::Value::Integer(n)) => (*n).clamp(1, i64::from(u16::MAX)) as u16,
            Some(toml::Value::String(s)) if s.starts_with("rows+") => {
                (rows as u16 + 1 + button_height + s[5..].parse::<u16>().unwrap_or(0)).max(2)
            }
            _ => u16::MAX,
        }
    }

    fn is_kept(&self, panel: &Panel, row: &Row, now: u64) -> bool {
        panel
            .keep
            .as_deref()
            .and_then(|keep| self.expr(keep))
            .is_some_and(|keep| {
                row.record
                    .as_ref()
                    .and_then(|at| {
                        let data = self.data.get(&*at.source)?;
                        Some((data, data.items.get(at.index)?))
                    })
                    .is_some_and(|(data, record)| {
                        keep.eval(&self.vars(Some(data), Some(record), now, 0))
                            .truthy()
                    })
            })
    }

    pub(super) fn get_section_window(
        &self,
        id: &str,
        section: &Panel,
        sub: &Built,
        now: u64,
    ) -> Option<Arc<SectionWindow>> {
        let Some(toml::Value::Integer(max)) = &section.height.max else {
            return None;
        };
        let kept = sub
            .rows
            .iter()
            .filter(|row| self.is_kept(section, row, now))
            .count();
        Some(Arc::new(SectionWindow {
            id: id.to_owned(),
            cap: usize::try_from(*max).unwrap_or(0).max(kept),
            overflow: sub.overflow.clone(),
        }))
    }

    pub(super) fn holds(
        &self,
        spec: &ActionSpec,
        row: Option<&Record>,
        data: &SourceData,
        now: u64,
    ) -> bool {
        spec.when.as_ref().is_none_or(|when| {
            let vars = self.vars(Some(data), row, now, 0);
            self.holds_expr(&filled(when, &vars), &vars)
        })
    }

    /// An action bound to a row (or to the panel when `row` is `None`), its templates filled.
    pub(super) fn bind(
        &self,
        spec: &ActionSpec,
        row: Option<&Record>,
        data: &SourceData,
        refresh: Option<&String>,
        now: u64,
    ) -> Option<Bound> {
        if !self.holds(spec, row, data, now) {
            return None;
        }
        let vars = self.vars(Some(data), row, now, 0);
        let fill = |text: &Option<String>| {
            text.as_deref()
                .map(|t| Template::render(t, &vars))
                .unwrap_or_default()
        };
        let request = match spec.action.as_str() {
            "refresh" => Request::Refresh(refresh.into_iter().cloned().collect()),
            "jump" => Request::Jump(fill(&spec.target)),
            "open_url" => Request::OpenUrl(fill(&spec.target)),
            "run" => Request::Run {
                argv: spec
                    .command
                    .iter()
                    .map(|arg| Template::render(arg, &vars))
                    .collect(),
                pane: spec.pane,
                zoom: spec.zoom,
                label: spec.text.as_ref().map(|t| Template::render(t, &vars)),
            },
            "send_to_master" => Request::SendToMaster(fill(&spec.text)),
            "send_to_agent" => Request::SendToAgent {
                block: fill(&spec.target),
                text: fill(&spec.text),
            },
            "copy" => Request::Copy(fill(&spec.text)),
            "edit_dashboard" => Request::EditDashboard,
            "open_editor" => Request::OpenEditor(fill(&spec.target)),
            "quit" => Request::Quit,
            "toggle_filter" => Request::ToggleFilter(fill(&spec.target)),
            "start_filter" => Request::StartFilter,
            "select" => Request::Select,
            "dropdown" | "none" => return None,
            other => Request::Plugin {
                action: other.to_owned(),
                item: row.cloned(),
                confirmed: spec.confirm.is_some(),
            },
        };
        let confirm = match &spec.confirm {
            Some(toml::Value::Boolean(true)) => Some("Run it?".to_owned()),
            Some(toml::Value::String(text)) => Some(Template::render(text, &vars)),
            _ => None,
        };
        let request = if spec.quit {
            Request::ThenQuit(Box::new(request))
        } else {
            request
        };
        Some(Bound { request, confirm })
    }
}

fn button_kind(name: Option<String>) -> ButtonKind {
    name.as_deref()
        .and_then(Theme::button_kind)
        .unwrap_or(BUTTON_KINDS[0].1)
}
