//! The dashboard model: one generic renderer for every panel of a definition (§17.1, §18). It
//! knows widgets, sources, layouts and actions, and nothing about workers or deploys: those are
//! entries of the default definition.

use std::collections::HashMap;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use rexomp_domain::expr::{Expr, Scope, Value as ExprValue};
use serde_json::{Map, Value};

use crate::data::{Record, SourceData, lookup};
use crate::def::{ActionSpec, Column, Definition, Definitions, Node, Panel, Size, StyleRule};
use crate::format::{Format, Template, Vars};
use crate::text::{self, Line, fit};
use crate::theme::Theme;

/// What an action asks the host to do (§18.3), resolved from the row it was taken on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Refresh(Vec<String>),
    /// A worker or master: `<session>|<window>`.
    Jump(String),
    OpenUrl(String),
    Run {
        argv: Vec<String>,
        pane: bool,
    },
    SendToMaster(String),
    SendToAgent {
        block: String,
        text: String,
    },
    Copy(String),
    EditDashboard,
    Plugin(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bound {
    pub request: Request,
    /// Asked first, in a modal.
    pub confirm: Option<String>,
}

#[derive(Clone, Debug)]
struct Hit {
    area: Rect,
    bound: Bound,
}

#[derive(Clone, Debug)]
struct Row {
    line: Line,
    bound: Option<Bound>,
    /// Takes a number (digits) or a `dN` key.
    keyed: bool,
    heading: bool,
}

#[derive(Clone, Debug)]
struct Built {
    id: String,
    title: Line,
    header: Option<Line>,
    rows: Vec<Row>,
    footer: Option<Line>,
    buttons: Vec<(String, String, Bound)>,
    keys: Vec<(String, Bound)>,
    row_keys: String,
    number: bool,
    hidden: bool,
    empty: String,
    overflow: String,
    min: u16,
    max: u16,
    priority: i64,
}

impl Built {
    fn chrome(&self) -> u16 {
        1 + u16::from(self.header.is_some())
            + u16::from(self.footer.is_some())
            + u16::from(!self.buttons.is_empty())
    }

    fn want(&self) -> u16 {
        // A panel with buttons draws no "empty" line in place of rows.
        let floor = u16::from(self.buttons.is_empty());
        let content = (self.rows.len() as u16).max(floor);
        let least = self.chrome() + floor;
        (self.chrome() + content).clamp(self.min.min(least), self.max.max(least))
    }
}

/// The modal asking before a confirmed action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub question: String,
    pub bound: Bound,
}

pub struct Dashboard {
    def: Definition,
    view: String,
    project: String,
    data: HashMap<String, SourceData>,
    /// The definition problem shown in the corner, when the live one is not the last edit.
    pub badge: Option<String>,
    pub confirm: Option<Confirm>,
    pub toast: Option<String>,
    pub help: bool,
    pub outline_buttons: bool,
    pending_d: bool,
    bindings: HashMap<String, Bound>,
    hits: Vec<Hit>,
}

impl Dashboard {
    pub fn new(def: Definition, view: &str, project: &str) -> Dashboard {
        Dashboard {
            def,
            view: view.to_owned(),
            project: project.to_owned(),
            data: HashMap::new(),
            badge: None,
            confirm: None,
            toast: None,
            help: false,
            outline_buttons: false,
            pending_d: false,
            bindings: HashMap::new(),
            hits: Vec::new(),
        }
    }

    pub fn definition(&self) -> &Definition {
        &self.def
    }

    /// Swaps in a new valid definition (hot reload).
    pub fn set_definition(&mut self, def: Definition) {
        self.def = def;
        self.badge = None;
    }

    pub fn set_data(&mut self, id: &str, data: SourceData) {
        self.data.insert(id.to_owned(), data);
    }

    pub fn data(&self, id: &str) -> Option<&SourceData> {
        self.data.get(id)
    }

    /// Source ids (`builtin:x`, `command:y`) the current view shows, for the scheduler.
    pub fn sources(&self, width: u16, height: u16) -> Vec<String> {
        let mut ids = Vec::new();
        if let Some(root) = self.root(width, height) {
            let mut panels = Vec::new();
            Definitions::panel_ids(&root, &mut panels);
            for id in panels {
                if let Some(source) = self.def.panels.get(&id).and_then(|p| p.source.clone())
                    && !ids.contains(&source)
                {
                    ids.push(source);
                }
            }
        }
        if let Some(view) = self.def.views.get(&self.view) {
            for text in [&view.header.left, &view.header.right] {
                for id in source_refs(text) {
                    let id = format!("builtin:{id}");
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
            }
        }
        ids
    }

    fn root(&self, width: u16, height: u16) -> Option<Node> {
        let view = self.def.views.get(&self.view)?;
        let vars = Screen {
            width,
            height,
            need: 0,
        };
        view.layouts
            .iter()
            .find(|rule| Expr::parse(&rule.when).is_ok_and(|e| e.eval(&vars).truthy()))
            .map(|rule| rule.root.clone())
    }

    /// Draws the whole view into `area` and remembers what each key and click does.
    pub fn render(&mut self, area: Rect, buf: &mut Buffer, now: u64) {
        self.bindings.clear();
        self.hits.clear();
        if area.width == 0 || area.height == 0 {
            return;
        }
        let header = self.header(area.width, now);
        header.draw(buf, area.x, area.y, area.width, Style::default());
        let body = Rect::new(
            area.x,
            area.y + 1,
            area.width,
            area.height.saturating_sub(1),
        );
        let mut placed: Vec<(Built, Rect)> = Vec::new();
        if let Some(root) = self.root(area.width, area.height) {
            self.place(&root, body, now, &mut placed);
        }
        let mut number = 0usize;
        let mut d_number = 0usize;
        for (built, rect) in &placed {
            self.draw_panel(built, *rect, buf, &mut number, &mut d_number);
        }
        if let Some(confirm) = &self.confirm {
            Self::modal(&[confirm.question.as_str(), "[y]es / [n]o"], area, buf);
        } else if self.help {
            let keys: Vec<String> = {
                let mut keys: Vec<&String> = self.bindings.keys().collect();
                keys.sort();
                keys.into_iter().map(|k| k.to_string()).collect()
            };
            let keys = format!("keys: {}", keys.join(" "));
            Self::modal(
                &[keys.as_str(), "e edit the dashboard · ? close"],
                area,
                buf,
            );
        } else if let Some(toast) = &self.toast {
            let mut line = Line::new();
            line.push(
                format!(" {toast} "),
                Style::default().fg(Color::Black).bg(Color::Yellow),
            );
            let y = area.y + area.height - 1;
            line.draw(buf, area.x, y, area.width, Style::default());
        }
    }

    fn header(&self, width: u16, now: u64) -> Line {
        let view = self.def.views.get(&self.view).cloned().unwrap_or_default();
        let vars = self.vars(None, None, now, width);
        let left = Template::render(&view.header.left, &vars);
        let mut right = Template::render(&view.header.right, &vars);
        if let Some(badge) = &self.badge {
            right = format!("⚠ {badge}  {right}");
        }
        let mut line = Line::new();
        let room = usize::from(width);
        // The left part keeps at least half the width; one space always separates the two.
        let right = text::cut(
            &right,
            room.saturating_sub(text::width(&left).min(room / 2) + 1),
        );
        let left = text::cut(&left, room.saturating_sub(text::width(&right) + 1));
        let gap = room.saturating_sub(text::width(&left) + text::width(&right));
        line.push(left, Theme::title())
            .push(" ".repeat(gap), Style::default());
        let badge_style = if self.badge.is_some() {
            Theme::warn()
        } else {
            Theme::dim()
        };
        line.push(right, badge_style);
        line
    }

    fn vars<'a>(
        &'a self,
        panel: Option<&'a SourceData>,
        row: Option<&'a Record>,
        now: u64,
        width: u16,
    ) -> PanelVars<'a> {
        PanelVars {
            all: &self.data,
            panel,
            row,
            project: &self.project,
            now,
            width,
            hidden: 0,
        }
    }

    /// Lays the node out in `area`: rows split widths, columns share heights by budget.
    fn place(&self, node: &Node, area: Rect, now: u64, out: &mut Vec<(Built, Rect)>) {
        match node {
            Node::Panel(id) => {
                if let Some(built) = self.build(id, area.width, now)
                    && !built.hidden
                {
                    out.push((built, area));
                }
            }
            Node::Row { row, .. } => {
                let widths = self.widths(row, area.width, now);
                let mut x = area.x;
                for (child, width) in row.iter().zip(widths) {
                    if width == 0 {
                        continue;
                    }
                    self.place(child, Rect::new(x, area.y, width, area.height), now, out);
                    // One blank column between columns.
                    x += width + 1;
                }
            }
            Node::Col { col, .. } => {
                let built: Vec<Option<Built>> = col
                    .iter()
                    .map(|child| match child {
                        Node::Panel(id) => self.build(id, area.width, now).filter(|b| !b.hidden),
                        _ => None,
                    })
                    .collect();
                let heights = Self::heights(&built, area.height);
                let mut y = area.y;
                for ((child, built), height) in col.iter().zip(built).zip(heights) {
                    if height == 0 {
                        continue;
                    }
                    let rect = Rect::new(area.x, y, area.width, height);
                    match (child, built) {
                        (Node::Panel(_), Some(built)) => out.push((built, rect)),
                        (Node::Panel(_), None) => {}
                        (nested, _) => self.place(nested, rect, now, out),
                    }
                    y += height;
                }
            }
        }
    }

    /// Column widths of a row: fixed and percentage sizes first, `fill` shares the rest.
    fn widths(&self, children: &[Node], width: u16, now: u64) -> Vec<u16> {
        let gaps = children.len().saturating_sub(1) as u16;
        let avail = width.saturating_sub(gaps);
        let need = children
            .iter()
            .filter(|child| matches!(Self::size(child), None | Some(Size::Fill(_))))
            .map(|child| self.need(child, now))
            .max()
            .unwrap_or(0);
        let mut widths: Vec<Option<u16>> = children
            .iter()
            .map(|child| match Self::size(child) {
                Some(Size::Columns(n)) => Some(n.min(avail)),
                Some(Size::Pct { pct, min, max, fit }) => {
                    let mut w = u32::from(avail) * u32::from(pct) / 100;
                    if let Some(fit) = fit
                        && let Ok(expr) = Expr::parse(&fit)
                        && let ExprValue::Num(cap) = expr.eval(&Screen {
                            width,
                            height: 0,
                            need,
                        })
                    {
                        w = w.min(cap.max(0.0) as u32);
                    }
                    let w = w as u16;
                    Some(
                        w.clamp(
                            min.unwrap_or(0),
                            max.unwrap_or(u16::MAX).max(min.unwrap_or(0)),
                        )
                        .min(avail),
                    )
                }
                _ => None,
            })
            .collect();
        let fixed: u16 = widths.iter().flatten().sum();
        let fills = widths.iter().filter(|w| w.is_none()).count() as u16;
        let rest = avail.saturating_sub(fixed);
        let mut first = true;
        for w in widths.iter_mut().filter(|w| w.is_none()) {
            let share = rest / fills.max(1) + if first { rest % fills.max(1) } else { 0 };
            first = false;
            *w = Some(share);
        }
        widths.into_iter().map(Option::unwrap_or_default).collect()
    }

    fn size(node: &Node) -> Option<Size> {
        match node {
            Node::Row { size, .. } | Node::Col { size, .. } => size.clone(),
            Node::Panel(_) => None,
        }
    }

    /// The width that shows every row of the node's panels whole (eclips' `need`).
    fn need(&self, node: &Node, now: u64) -> u16 {
        let mut ids = Vec::new();
        Definitions::panel_ids(node, &mut ids);
        ids.iter()
            .filter_map(|id| self.build(id, u16::MAX / 2, now))
            .map(|built| {
                built
                    .rows
                    .iter()
                    .map(|row| row.line.width())
                    .max()
                    .unwrap_or(0) as u16
            })
            .max()
            .unwrap_or(0)
    }

    /// Heights in a column: minimums by priority first, then the rest up to each panel's want.
    fn heights(built: &[Option<Built>], height: u16) -> Vec<u16> {
        let mut out = vec![0u16; built.len()];
        let mut order: Vec<usize> = (0..built.len()).filter(|i| built[*i].is_some()).collect();
        order.sort_by_key(|i| std::cmp::Reverse(built[*i].as_ref().map_or(0, |b| b.priority)));
        let mut left = height;
        for &i in &order {
            let Some(b) = &built[i] else { continue };
            let min = b.min.max(b.chrome() + 1).min(b.want());
            if min <= left {
                out[i] = min;
                left -= min;
            }
        }
        for &i in &order {
            let Some(b) = &built[i] else { continue };
            if out[i] == 0 {
                continue;
            }
            let more = b.want().saturating_sub(out[i]).min(left);
            out[i] += more;
            left -= more;
        }
        out
    }

    fn panel_data(&self, panel: &Panel) -> Option<&SourceData> {
        let source = panel.source.as_deref()?;
        self.data.get(source)
    }

    /// One panel at `width`: its rows filtered, sorted, grouped and formatted.
    fn build(&self, id: &str, width: u16, now: u64) -> Option<Built> {
        let panel = self.def.panels.get(id)?;
        let data = self.panel_data(panel);
        let missing = panel.source.is_some()
            && data.is_none_or(|d| {
                d.items.is_empty() && d.meta.is_empty() && d.text.is_none() && d.error.is_some()
            });
        let empty_data = SourceData::default();
        let source = data.unwrap_or(&empty_data);
        let mut records: Vec<&Record> = source.items.iter().collect();
        if let Some(filter) = panel.filter.as_deref().and_then(|f| Expr::parse(f).ok()) {
            records.retain(|row| filter.eval(&RowScope { row, now }).truthy());
        }
        for key in panel.sort.iter().rev() {
            let desc = key.order.as_deref() == Some("desc");
            records.sort_by(|a, b| {
                let ordering = compare(a.get(&key.field), b.get(&key.field));
                if desc { ordering.reverse() } else { ordering }
            });
        }
        let hidden = match panel.hide_when.as_deref() {
            Some("empty") => records.is_empty() && source.text.is_none(),
            Some("source_missing") => missing,
            Some("never") | None => false,
            Some(expr) => {
                Expr::parse(expr).is_ok_and(|e| e.eval(&PanelScope { data: source }).truthy())
            }
        };
        let vars = self.vars(Some(source), None, now, width);
        let title = {
            let mut line = Line::new();
            let title = Template::render(&panel.title, &vars);
            line.push(title.clone(), Theme::title());
            let rule = usize::from(width).saturating_sub(text::width(&title) + 1);
            if rule > 0 {
                line.push(format!(" {}", "─".repeat(rule)), Theme::dim());
            }
            line
        };
        let template_line = |text: &str| {
            let mut line = Line::new();
            line.push(Template::render(text, &vars), Theme::dim());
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
        let row_keys = panel.row_keys.clone().unwrap_or_else(|| "none".to_owned());
        let number = panel.number_rows || row_keys != "none";
        let content_width = if number {
            width.saturating_sub(3)
        } else {
            width
        };
        let rows = match panel.widget.as_str() {
            "table" => self.table(panel, &records, content_width, now),
            "list" => self.list(panel, &records, source, now, content_width),
            "kv" => self.kv(panel, &records, source, now),
            "meter" => self.meters(&records, content_width, now),
            "sparkline" => Self::sparkline(panel, &records, content_width),
            "text" => Self::text(source, panel, content_width),
            "log" => Self::log(panel, &records),
            "badges" => Self::badges(panel, &records, content_width),
            _ => Vec::new(),
        };
        let keys = panel
            .keys
            .iter()
            .filter_map(|(key, spec)| {
                self.bind(spec, None, source, now)
                    .map(|bound| (key.clone(), bound))
            })
            .collect();
        let buttons = panel
            .buttons
            .iter()
            .filter(|button| {
                button.when.as_deref().is_none_or(|w| {
                    Expr::parse(w).is_ok_and(|e| e.eval(&PanelScope { data: source }).truthy())
                })
            })
            .filter_map(|button| {
                self.bind(&button.spec(), None, source, now)
                    .map(|bound| (button.key.clone(), button.label.clone(), bound))
            })
            .collect();
        let max = match &panel.height.max {
            Some(toml::Value::Integer(n)) => (*n).clamp(1, i64::from(u16::MAX)) as u16,
            Some(toml::Value::String(s)) if s.starts_with("rows+") => {
                (rows.len() as u16 + 1 + s[5..].parse::<u16>().unwrap_or(0)).max(2)
            }
            _ => u16::MAX,
        };
        Some(Built {
            id: id.to_owned(),
            title,
            header,
            rows,
            footer,
            buttons,
            keys,
            row_keys,
            number,
            hidden,
            empty: panel.empty.clone(),
            overflow: panel.overflow.clone(),
            min: panel.height.min,
            max: max.saturating_add(
                u16::from(panel.header.is_some()) + u16::from(panel.footer.is_some()),
            ),
            priority: panel.height.priority,
        })
    }

    /// An action bound to a row (or to the panel when `row` is `None`), its templates filled.
    fn bind(
        &self,
        spec: &ActionSpec,
        row: Option<&Record>,
        data: &SourceData,
        now: u64,
    ) -> Option<Bound> {
        let vars = self.vars(Some(data), row, now, 0);
        if let Some(when) = &spec.when {
            let holds = Expr::parse(when).is_ok_and(|e| e.eval(&Either { row, data }).truthy());
            if !holds {
                return None;
            }
        }
        let fill = |text: &Option<String>| {
            text.as_deref()
                .map(|t| Template::render(t, &vars))
                .unwrap_or_default()
        };
        let request = match spec.action.as_str() {
            "refresh" => Request::Refresh(Vec::new()),
            "jump" => Request::Jump(fill(&spec.target)),
            "open_url" => Request::OpenUrl(fill(&spec.target)),
            "run" => Request::Run {
                argv: spec
                    .command
                    .iter()
                    .map(|arg| Template::render(arg, &vars))
                    .collect(),
                pane: spec.pane,
            },
            "send_to_master" => Request::SendToMaster(fill(&spec.text)),
            "send_to_agent" => Request::SendToAgent {
                block: fill(&spec.target),
                text: fill(&spec.text),
            },
            "copy" => Request::Copy(fill(&spec.text)),
            "edit_dashboard" => Request::EditDashboard,
            "none" => return None,
            other => Request::Plugin(other.to_owned()),
        };
        let confirm = match &spec.confirm {
            Some(toml::Value::Boolean(true)) => Some("Run it?".to_owned()),
            Some(toml::Value::String(text)) => Some(Template::render(text, &vars)),
            _ => None,
        };
        Some(Bound { request, confirm })
    }

    fn cell_style(rule: Option<&StyleRule>, row: &Record) -> Style {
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

    /// eclips' column rules: fixed columns fit their content; flex columns share the rest up to
    /// their caps; under `protect`, columns are dropped by `drop` order.
    fn table(&self, panel: &Panel, records: &[&Record], width: u16, now: u64) -> Vec<Row> {
        let cells: Vec<Vec<String>> = records
            .iter()
            .map(|row| {
                panel
                    .columns
                    .iter()
                    .map(|c| Self::cell(c, row, now))
                    .collect()
            })
            .collect();
        let natural: Vec<usize> = (0..panel.columns.len())
            .map(|i| {
                cells
                    .iter()
                    .map(|row| text::width(&row[i]))
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let mut shown: Vec<bool> = vec![true; panel.columns.len()];
        let widths = loop {
            let widths = Self::column_widths(&panel.columns, &natural, &shown, usize::from(width));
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
            order.sort_by_key(|i| rank(records[*i]));
        }
        for i in order {
            let row = records[i];
            if let Some(by) = &panel.group_by {
                let value = Format::text(row.get(by).unwrap_or(&Value::Null));
                if group.as_deref() != Some(value.as_str()) {
                    let mut line = Line::new();
                    line.push(
                        value.clone(),
                        Theme::warn().add_modifier(ratatui::style::Modifier::BOLD),
                    );
                    rows.push(Row {
                        line,
                        bound: None,
                        keyed: false,
                        heading: true,
                    });
                    group = Some(value);
                }
            }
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
                line.push(
                    fit(&cells[i][c], widths[c], right),
                    Self::cell_style(column.style.as_ref(), row),
                );
            }
            let data = self.panel_data(panel).cloned().unwrap_or_default();
            rows.push(Row {
                line,
                bound: panel
                    .row_action
                    .as_ref()
                    .and_then(|spec| self.bind(spec, Some(row), &data, now)),
                keyed: true,
                heading: false,
            });
        }
        rows
    }

    fn column_widths(
        columns: &[Column],
        natural: &[usize],
        shown: &[bool],
        width: usize,
    ) -> Vec<usize> {
        let mut widths = vec![0usize; columns.len()];
        let visible: Vec<usize> = (0..columns.len()).filter(|i| shown[*i]).collect();
        let gaps = visible.len().saturating_sub(1);
        let mut used = gaps;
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
                Some(toml::Value::Integer(n)) => {
                    usize::try_from(*n).unwrap_or(0).min(natural[i].max(1))
                }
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

    fn list(
        &self,
        panel: &Panel,
        records: &[&Record],
        data: &SourceData,
        now: u64,
        width: u16,
    ) -> Vec<Row> {
        let template = panel.line.clone().unwrap_or_else(|| "{value}".to_owned());
        records
            .iter()
            .map(|row| {
                let vars = self.vars(Some(data), Some(row), now, width);
                let mut line = Line::new();
                line.push(
                    Template::render(&template, &vars),
                    Self::cell_style(panel.style.as_ref(), row),
                );
                let bound = panel
                    .row_action
                    .as_ref()
                    .and_then(|spec| self.bind(spec, Some(row), data, now));
                Row {
                    keyed: bound.is_some(),
                    line,
                    bound,
                    heading: false,
                }
            })
            .collect()
    }

    fn kv(&self, panel: &Panel, records: &[&Record], data: &SourceData, now: u64) -> Vec<Row> {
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
                Row {
                    line,
                    bound: None,
                    keyed: false,
                    heading: false,
                }
            })
            .collect()
    }

    /// eclips' claude meters: a `■` bar of `W − 35` (plus 13 without the reset column under 6),
    /// green under 50%, yellow under 80%, red above.
    fn meters(&self, records: &[&Record], width: u16, now: u64) -> Vec<Row> {
        let label_width = records
            .iter()
            .map(|r| text::width(&Format::text(r.get("label").unwrap_or(&Value::Null))))
            .max()
            .unwrap_or(0)
            .min(14);
        let mut bar = usize::from(width).saturating_sub(35);
        let with_reset = bar >= 6;
        if !with_reset {
            bar += 13;
        }
        records
            .iter()
            .map(|row| {
                let pct = row
                    .get("pct")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
                    .clamp(0.0, 100.0);
                let style = Style::default().fg(if pct < 50.0 {
                    Color::Green
                } else if pct < 80.0 {
                    Color::Yellow
                } else {
                    Color::Red
                });
                let filled = ((pct / 100.0) * bar as f64).round() as usize;
                let mut line = Line::new();
                line.push(
                    fit(
                        &Format::text(row.get("label").unwrap_or(&Value::Null)),
                        label_width,
                        false,
                    ),
                    Style::default(),
                )
                .push(" ", Style::default())
                .push("■".repeat(filled), style)
                .push("■".repeat(bar.saturating_sub(filled)), Theme::dim())
                .push(format!(" {:>3}%", pct.round() as i64), style);
                if with_reset && let Some(reset) = row.get("resets_at").filter(|v| !v.is_null()) {
                    line.push(
                        format!("  {}", Format::apply("reset", reset, now)),
                        Theme::dim(),
                    );
                }
                if let Some(extra) = row.get("text").filter(|v| !v.is_null()) {
                    line.push(format!("  {}", Format::text(extra)), Theme::dim());
                }
                Row {
                    line,
                    bound: None,
                    keyed: false,
                    heading: false,
                }
            })
            .collect()
    }

    fn sparkline(panel: &Panel, records: &[&Record], width: u16) -> Vec<Row> {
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
        line.push(spark, Style::default().fg(Color::Cyan));
        vec![Row {
            line,
            bound: None,
            keyed: false,
            heading: false,
        }]
    }

    /// A markdown subset: headings bold, list items with `•`, `code` in accent; wrapped.
    fn text(data: &SourceData, panel: &Panel, width: u16) -> Vec<Row> {
        let source = data
            .text
            .clone()
            .or_else(|| data.meta.get("text").map(Format::text))
            .unwrap_or_default();
        let _ = panel;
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
                rows.push(Row {
                    line,
                    bound: None,
                    keyed: false,
                    heading: false,
                });
            }
        }
        rows
    }

    fn log(panel: &Panel, records: &[&Record]) -> Vec<Row> {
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
                Row {
                    line,
                    bound: None,
                    keyed: false,
                    heading: false,
                }
            })
            .collect()
    }

    fn badges(panel: &Panel, records: &[&Record], width: u16) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut line = Line::new();
        for row in records {
            let label = format!(
                "[{}]",
                Format::text(row.get("label").unwrap_or(&Value::Null))
            );
            if line.width() + text::width(&label) + 1 > usize::from(width) && line.width() > 0 {
                rows.push(Row {
                    line: std::mem::take(&mut line),
                    bound: None,
                    keyed: false,
                    heading: false,
                });
            }
            if line.width() > 0 {
                line.push(" ", Style::default());
            }
            line.push(label, Self::cell_style(panel.style.as_ref(), row));
        }
        if line.width() > 0 {
            rows.push(Row {
                line,
                bound: None,
                keyed: false,
                heading: false,
            });
        }
        rows
    }

    fn draw_panel(
        &mut self,
        built: &Built,
        rect: Rect,
        buf: &mut Buffer,
        number: &mut usize,
        d_number: &mut usize,
    ) {
        let (x, w) = (rect.x, rect.width);
        let mut y = rect.y;
        let bottom = rect.y + rect.height;
        built.title.draw(buf, x, y, w, Style::default());
        y += 1;
        if let Some(header) = &built.header
            && y < bottom
        {
            header.draw(buf, x, y, w, Style::default());
            y += 1;
        }
        let tail = u16::from(built.footer.is_some()) + u16::from(!built.buttons.is_empty());
        let room = bottom.saturating_sub(y).saturating_sub(tail);
        let rows = &built.rows;
        if rows.is_empty() && built.buttons.is_empty() && room > 0 {
            Line::new().push(built.empty.clone(), Theme::dim()).draw(
                buf,
                x,
                y,
                w,
                Style::default(),
            );
            y += 1;
        }
        let fits = rows.len() <= usize::from(room);
        let show = if fits {
            rows.len()
        } else {
            usize::from(room.saturating_sub(1))
        };
        for row in rows.iter().take(show) {
            let mut line = Line::new();
            if built.number {
                let key = if row.keyed && !row.heading {
                    match built.row_keys.as_str() {
                        "d" if row.bound.is_some() => {
                            *d_number += 1;
                            (*d_number <= 9).then(|| format!("d{d_number}"))
                        }
                        "d" => None,
                        _ => {
                            *number += 1;
                            (*number <= 9).then(|| number.to_string())
                        }
                    }
                } else {
                    None
                };
                let label = key.clone().unwrap_or_default();
                line.push(fit(&label, 2, true), Theme::dim())
                    .push(" ", Style::default());
                if let (Some(key), Some(bound)) = (key, &row.bound) {
                    self.bindings.insert(key, bound.clone());
                }
            }
            line.spans.extend(row.line.spans.iter().cloned());
            line.draw(buf, x, y, w, Style::default());
            if let Some(bound) = &row.bound {
                self.hits.push(Hit {
                    area: Rect::new(x, y, w, 1),
                    bound: bound.clone(),
                });
            }
            y += 1;
        }
        if !fits && y < bottom.saturating_sub(tail) {
            let hidden = rows.len() - show;
            let text = built.overflow.replace("{hidden}", &hidden.to_string());
            Line::new()
                .push(text, Theme::dim())
                .draw(buf, x, y, w, Style::default());
        }
        let mut y = bottom.saturating_sub(tail);
        if let Some(footer) = &built.footer
            && y < bottom
        {
            footer.draw(buf, x, y, w, Style::default());
            y += 1;
        }
        if !built.buttons.is_empty() && y < bottom {
            let (cap, body) = Theme::button(self.outline_buttons);
            let mut line = Line::new();
            let mut col = x;
            for (key, label, bound) in &built.buttons {
                let pill_cap = format!(" {key} ");
                let pill_body = format!(" {label} ");
                let pill = text::width(&pill_cap) + text::width(&pill_body);
                if usize::from(col - x) + pill > usize::from(w) {
                    break;
                }
                self.hits.push(Hit {
                    area: Rect::new(col, y, pill as u16, 1),
                    bound: bound.clone(),
                });
                self.bindings.insert(key.clone(), bound.clone());
                line.push(pill_cap, cap)
                    .push(pill_body, body)
                    .push(" ", Style::default());
                col += pill as u16 + 1;
            }
            line.draw(buf, x, y, w, Style::default());
        }
        for (key, bound) in &built.keys {
            let bound = match &bound.request {
                Request::Refresh(_) => Bound {
                    request: Request::Refresh(vec![
                        self.def
                            .panels
                            .get(&built.id)
                            .and_then(|p| p.source.clone())
                            .unwrap_or_default(),
                    ]),
                    confirm: None,
                },
                _ => bound.clone(),
            };
            self.bindings.insert(key.clone(), bound);
        }
    }

    /// A centered box; long lines wrap to the area's width.
    fn modal(lines: &[&str], area: Rect, buf: &mut Buffer) {
        let room = usize::from(area.width.saturating_sub(4)).max(1);
        let wrapped: Vec<String> = lines.iter().flat_map(|line| wrap(line, room)).collect();
        let inner = wrapped.iter().map(|l| text::width(l)).max().unwrap_or(0);
        let width = (inner + 4).min(usize::from(area.width)) as u16;
        let x = area.x + (area.width - width) / 2;
        let top = area.y + area.height.saturating_sub(wrapped.len() as u16 + 2) / 2;
        let style = Style::default().fg(Color::Black).bg(Color::Yellow);
        for (i, line) in std::iter::once(String::new())
            .chain(wrapped)
            .chain(std::iter::once(String::new()))
            .enumerate()
        {
            let y = top + i as u16;
            if y >= area.y + area.height {
                break;
            }
            Line::new()
                .push(format!("  {line}"), style)
                .draw(buf, x, y, width, style);
        }
    }

    /// A key press; returns what to run (after a confirmation when the action asks for one).
    pub fn key(&mut self, key: &str) -> Option<Request> {
        self.toast = None;
        if let Some(confirm) = self.confirm.take() {
            return (key == "y" || key == "Enter").then_some(confirm.bound.request);
        }
        if self.help {
            self.help = false;
            return None;
        }
        if key == "?" {
            self.help = true;
            return None;
        }
        if key == "e" && !self.bindings.contains_key("e") {
            return Some(Request::EditDashboard);
        }
        let key = if std::mem::take(&mut self.pending_d) {
            format!("d{key}")
        } else if key == "d"
            && self
                .bindings
                .keys()
                .any(|k| k.starts_with('d') && k.len() > 1)
            && !self.bindings.contains_key("d")
        {
            self.pending_d = true;
            return None;
        } else {
            key.to_owned()
        };
        let bound = self.bindings.get(&key)?.clone();
        self.fire(bound)
    }

    /// A left click at a cell.
    pub fn click(&mut self, x: u16, y: u16) -> Option<Request> {
        self.toast = None;
        if self.confirm.is_some() {
            return None;
        }
        let hit = self.hits.iter().find(|hit| {
            x >= hit.area.x
                && x < hit.area.x + hit.area.width
                && y >= hit.area.y
                && y < hit.area.y + hit.area.height
        })?;
        let bound = hit.bound.clone();
        self.fire(bound)
    }

    fn fire(&mut self, bound: Bound) -> Option<Request> {
        match bound.confirm.clone() {
            Some(question) => {
                self.confirm = Some(Confirm { question, bound });
                None
            }
            None => Some(bound.request),
        }
    }
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        if !line.is_empty() && text::width(&line) + 1 + text::width(word) > width {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    out.push(line);
    out
}

fn compare(a: Option<&Value>, b: Option<&Value>) -> std::cmp::Ordering {
    match (a.and_then(Value::as_f64), b.and_then(Value::as_f64)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        _ => Format::text(a.unwrap_or(&Value::Null)).cmp(&Format::text(b.unwrap_or(&Value::Null))),
    }
}

/// The ids named by `{source:<id>…}` in a template.
pub fn source_refs(template: &str) -> Vec<String> {
    template
        .split("{source:")
        .skip(1)
        .filter_map(|rest| {
            let end = rest.find(['|', '/', '}'])?;
            Some(rest[..end].to_owned())
        })
        .collect()
}

fn to_expr(value: &Value) -> ExprValue {
    match value {
        Value::Null => ExprValue::Null,
        Value::Bool(b) => ExprValue::Bool(*b),
        Value::Number(n) => ExprValue::Num(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => ExprValue::Str(s.clone()),
        other => ExprValue::Str(other.to_string()),
    }
}

struct Screen {
    width: u16,
    height: u16,
    need: u16,
}

impl Scope for Screen {
    fn get(&self, path: &str) -> ExprValue {
        match path {
            "width" => ExprValue::Num(f64::from(self.width)),
            "height" => ExprValue::Num(f64::from(self.height)),
            "need" => ExprValue::Num(f64::from(self.need)),
            _ => ExprValue::Null,
        }
    }
}

struct RowScope<'a> {
    row: &'a Record,
    now: u64,
}

impl Scope for RowScope<'_> {
    fn get(&self, path: &str) -> ExprValue {
        if path == "now" {
            return ExprValue::Num(self.now as f64);
        }
        let path = path.strip_prefix("row.").unwrap_or(path);
        to_expr(lookup(&Value::Object(self.row.clone()), path).unwrap_or(&Value::Null))
    }
}

struct PanelScope<'a> {
    data: &'a SourceData,
}

impl Scope for PanelScope<'_> {
    fn get(&self, path: &str) -> ExprValue {
        match path {
            "count" | "items" => ExprValue::Num(self.data.items.len() as f64),
            "stale" => ExprValue::Bool(self.data.stale),
            _ => {
                let meta = Value::Object(self.data.meta.clone());
                to_expr(
                    path.strip_prefix("meta.")
                        .and_then(|p| lookup(&meta, p))
                        .unwrap_or(&Value::Null),
                )
            }
        }
    }
}

/// Row fields first, then the panel's.
struct Either<'a> {
    row: Option<&'a Record>,
    data: &'a SourceData,
}

impl Scope for Either<'_> {
    fn get(&self, path: &str) -> ExprValue {
        if let Some(row) = self.row
            && let Some(value) = lookup(
                &Value::Object(row.clone()),
                path.strip_prefix("row.").unwrap_or(path),
            )
        {
            return to_expr(value);
        }
        PanelScope { data: self.data }.get(path)
    }
}

/// Template variables of a panel, a row, and every source.
struct PanelVars<'a> {
    all: &'a HashMap<String, SourceData>,
    panel: Option<&'a SourceData>,
    row: Option<&'a Record>,
    project: &'a str,
    now: u64,
    width: u16,
    hidden: usize,
}

impl Vars for PanelVars<'_> {
    fn value(&self, path: &str) -> Value {
        if let Some(rest) = path.strip_prefix("source:") {
            let (id, inner) = rest.split_once('/').unwrap_or((rest, ""));
            let Some(data) = self
                .all
                .get(&format!("builtin:{id}"))
                .or_else(|| self.all.get(&format!("command:{id}")))
            else {
                return Value::Null;
            };
            if inner.is_empty() {
                return Value::Array(data.items.iter().cloned().map(Value::Object).collect());
            }
            let whole = serde_json::to_value(data).unwrap_or(Value::Null);
            return lookup(&whole, inner).cloned().unwrap_or(Value::Null);
        }
        match path {
            "project" => return Value::String(self.project.to_owned()),
            "now" => return Value::from(self.now),
            "width" => return Value::from(self.width),
            "hidden" => return Value::from(self.hidden),
            _ => {}
        }
        if let Some(row) = self.row
            && let Some(value) = lookup(
                &Value::Object(row.clone()),
                path.strip_prefix("row.").unwrap_or(path),
            )
        {
            return value.clone();
        }
        let Some(data) = self.panel else {
            return Value::Null;
        };
        match path {
            "fetched_at" => data.fetched_at.map_or(Value::Null, Value::from),
            "stale" => Value::Bool(data.stale),
            "refreshing" => Value::Bool(data.refreshing),
            "count" => Value::from(data.items.len()),
            "error" => data.error.clone().map_or(Value::Null, Value::String),
            _ => path
                .strip_prefix("meta.")
                .and_then(|p| lookup(&Value::Object(data.meta.clone()), p).cloned())
                .unwrap_or(Value::Null),
        }
    }

    fn now(&self) -> u64 {
        self.now
    }
}

impl Vars for Map<String, Value> {
    fn value(&self, path: &str) -> Value {
        lookup(&Value::Object(self.clone()), path)
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn now(&self) -> u64 {
        0
    }
}

#[cfg(test)]
mod tests;
