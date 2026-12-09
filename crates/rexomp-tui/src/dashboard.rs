//! The dashboard model: one generic renderer for every panel of a definition (§17.1, §18). It
//! knows widgets, sources, layouts and actions, and nothing about rexompTabs or deploys: those are
//! entries of the default definition.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph, Widget, Wrap};
use rexomp_domain::expr::{Expr, Scope, Value as ExprValue};
use serde_json::{Map, Value};
use unicode_width::UnicodeWidthChar;

use crate::button::images::Images;
use crate::button::{self, Compact, Face, Look, State};
use crate::data::{Record, SourceData, lookup_record};
use crate::def::{
    ActionSpec, Button, Column, Definition, Definitions, Header, Node, Panel, Segments, Size,
    StyleRule,
};
use crate::dropdown::{Dropdown, Step};
use crate::format::{Format, Template, Vars};
use crate::text::{self, Line, fit};
use crate::theme::{BUTTON_KINDS, ButtonKind, Theme};

pub const DOUBLE_CLICK_MS: u64 = 400;
pub const TOAST_MS: u64 = 5_000;
/// Parsed expressions kept at most; templated ones vary with the data.
const EXPRS_KEPT: usize = 1024;
const FILTER_FIELD_WIDTH: usize = 9;

/// What an action asks the host to do (§18.3), resolved from the row it was taken on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    Refresh(Vec<String>),
    /// A rexompTab or master: `<session>|<window>`.
    Jump(String),
    OpenUrl(String),
    Run {
        argv: Vec<String>,
        pane: bool,
        /// The service pane's label (the action's `text`), else the command line.
        label: Option<String>,
    },
    SendToMaster(String),
    SendToAgent {
        block: String,
        text: String,
    },
    Copy(String),
    EditDashboard,
    /// A path in the configured editor (`editor.command`).
    OpenEditor(String),
    /// Ends the band (`q` in the Work pane, as in rexomp 0.x).
    Quit,
    ToggleFilter(String),
    StartFilter,
    /// `plugin:<plugin>/<action>`, on the row it was bound to.
    Plugin {
        action: String,
        item: Option<Record>,
        /// The user confirmed it in a modal.
        confirmed: bool,
    },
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
    row: Option<usize>,
}

#[derive(Clone, Debug)]
struct Row {
    line: Line,
    bound: Option<Bound>,
    /// Takes a number (digits) or a `dN` key.
    keyed: bool,
    heading: bool,
    record: Option<RowRef>,
    icons: Vec<BuiltIcon>,
    window: Option<Arc<SectionWindow>>,
}

#[derive(Debug, PartialEq)]
struct SectionWindow {
    id: String,
    cap: usize,
    overflow: String,
}

#[derive(Clone, Debug)]
struct BuiltIcon {
    key: String,
    label: String,
    kind: ButtonKind,
    bound: Bound,
}

impl BuiltIcon {
    fn face(&self) -> Face<'_> {
        Face {
            key: &self.key,
            label: &self.label,
            kind: self.kind,
        }
    }
}

/// A row's record: the index of the item in its source.
#[derive(Clone, Debug)]
struct RowRef {
    source: Arc<str>,
    index: usize,
}

#[derive(Clone, Debug)]
enum Press {
    Fire(Bound),
    Open(String),
}

#[derive(Clone, Debug)]
struct BuiltButton {
    key: String,
    label: String,
    kind: ButtonKind,
    press: Press,
    enabled: bool,
    row: Option<Button>,
}

impl BuiltButton {
    fn face(&self) -> Face<'_> {
        Face {
            key: &self.key,
            label: &self.label,
            kind: self.kind,
        }
    }
}

#[derive(Clone, Debug)]
struct Built {
    id: String,
    title: Line,
    /// The plain title, for a frame's top border.
    title_text: String,
    /// Drawn as a btop box: borders take a column on each side and the footer sits in the bottom one.
    frame: bool,
    /// No title and no border: only the content (`frame = "none"`).
    bare: bool,
    border: Option<Style>,
    title_style: Style,
    header: Option<Line>,
    /// A table's column labels.
    labels: Option<Line>,
    hint: Option<String>,
    /// The last panel of its column, where the hint shows.
    last: bool,
    gap: u16,
    /// The width that shows the rows whole (eclips' `need`), 0 when unknown.
    need: u16,
    rows: Vec<Row>,
    footer: Option<Line>,
    buttons: Vec<BuiltButton>,
    /// Rows the button bar reserves at this width, its margins included.
    button_height: u16,
    look: Look,
    flush: bool,
    keys: Vec<(String, Bound)>,
    row_keys: String,
    number: bool,
    /// Columns reserved before each row for its key: 3 for digits, 4 for a table's ` c1 `.
    key_width: u16,
    hidden: bool,
    empty: Vec<String>,
    overflow: String,
    min: u16,
    max: u16,
    priority: i64,
    fill: bool,
}

impl Built {
    fn chrome(&self) -> u16 {
        u16::from(!self.bare)
            + u16::from(self.header.is_some())
            + u16::from(self.labels.is_some())
            + u16::from((self.frame && !self.bare) || self.footer.is_some())
            + self.button_height
    }

    fn want(&self) -> u16 {
        // A panel with buttons draws no "empty" line in place of rows.
        let floor = u16::from(self.buttons.is_empty());
        let content = (self.rows.len() as u16).max(floor * self.empty.len() as u16);
        let least = self.chrome() + floor;
        if self.fill {
            return u16::MAX;
        }
        (self.chrome() + content).clamp(self.min.min(least), self.max.max(least)) + self.gap
    }
}

/// The modal asking before a confirmed action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub question: String,
    pub bound: Bound,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StackPane {
    pub panels: Vec<String>,
    pub label: String,
    pub rows: Option<u16>,
}

pub struct Dashboard {
    def: Definition,
    view: String,
    solo: Option<Node>,
    project: String,
    data: HashMap<String, SourceData>,
    /// The definition problem shown in the corner, when the live one is not the last edit.
    pub badge: Option<String>,
    pub confirm: Option<Confirm>,
    /// The toast text and the time (ms) it disappears at.
    pub toast: Option<(String, u64)>,
    pub help: bool,
    /// The button design in use (`ui.button_style`, `ui.icons`).
    pub look: Look,
    /// A config problem shown in the corner when no definition problem is.
    pub warning: Option<String>,
    /// The mouse position, for hover.
    pub hover: Option<(u16, u16)>,
    /// Where the left button went down, until it comes up.
    pressed: Option<(u16, u16)>,
    pointing: bool,
    /// The keyboard-focused button, by drawing order.
    focus: Option<usize>,
    /// The enabled buttons of the last frame, in drawing order.
    focusable: Vec<Bound>,
    /// Tab moves the keyboard between the buttons and the rows with an action.
    in_rows: bool,
    row_focus: Option<usize>,
    last_click: Option<(u64, usize)>,
    /// The rows with an action of the last frame, in drawing order.
    selectable: Vec<Bound>,
    scroll: HashMap<String, usize>,
    wheel_focus: Option<usize>,
    /// The `/` filter of the filterable panels, and whether keys type into it.
    filter: String,
    typing: bool,
    /// The letter of a lettered row key (`d` of `d1`) typed first.
    pending: Option<String>,
    /// Keys of disabled buttons: they do nothing rather than fall through to a view key.
    inert: Vec<String>,
    bindings: HashMap<String, Bound>,
    hits: Vec<Hit>,
    lists: Vec<(Rect, String)>,
    choices: [Rect; 2],
    dropdown: Option<Dropdown>,
    menus: Vec<(String, Dropdown)>,
    /// Expression texts parsed once: layout rules, filters, `when` and `enabled`.
    exprs: RefCell<HashMap<String, Option<Arc<Expr>>>>,
    filters_off: HashSet<String>,
    pub images: Option<Images>,
}

impl Dashboard {
    pub fn new(def: Definition, view: &str, project: &str) -> Dashboard {
        Dashboard {
            def,
            view: view.to_owned(),
            solo: None,
            project: project.to_owned(),
            data: HashMap::new(),
            badge: None,
            confirm: None,
            toast: None,
            help: false,
            look: Look::default(),
            warning: None,
            hover: None,
            pressed: None,
            pointing: false,
            focus: None,
            focusable: Vec::new(),
            in_rows: false,
            row_focus: None,
            last_click: None,
            selectable: Vec::new(),
            scroll: HashMap::new(),
            wheel_focus: None,
            filter: String::new(),
            typing: false,
            pending: None,
            inert: Vec::new(),
            bindings: HashMap::new(),
            hits: Vec::new(),
            lists: Vec::new(),
            choices: [Rect::default(); 2],
            dropdown: None,
            menus: Vec::new(),
            exprs: RefCell::default(),
            filters_off: HashSet::new(),
            images: None,
        }
    }

    fn get_look(&self) -> Look {
        Look {
            images: self.look.images && self.images.is_some(),
            ..self.look
        }
    }

    pub fn definition(&self) -> &Definition {
        &self.def
    }

    pub fn isolate(&mut self, panels: &[String]) {
        self.solo = Some(match panels {
            [panel] => Node::Panel(panel.clone()),
            _ => Node::Col {
                col: panels.iter().cloned().map(Node::Panel).collect(),
                size: None,
            },
        });
    }

    pub fn get_panes(&self, width: u16, height: u16) -> Vec<Vec<String>> {
        match self
            .def
            .views
            .get(&self.view)
            .map(|view| &view.panes)
            .filter(|panes| !panes.is_empty())
        {
            Some(panes) => panes.iter().map(|pane| pane.panels().to_vec()).collect(),
            None => self
                .root(width, height)
                .map(|root| {
                    let mut ids = Vec::new();
                    Definitions::panel_ids(root, &mut ids);
                    ids
                })
                .unwrap_or_default()
                .into_iter()
                .map(|id| vec![id])
                .collect(),
        }
    }

    pub fn measure_pane(&self, width: u16, now: u64) -> Option<StackPane> {
        let root = self.solo.as_ref()?;
        let mut panels = Vec::new();
        Definitions::panel_ids(root, &mut panels);
        let built: Vec<Built> = panels
            .iter()
            .filter_map(|id| self.build(id, width, now))
            .filter(|built| !built.hidden)
            .collect();
        let first = built.first()?;
        let label = match panels.as_slice() {
            [id] if first.title_text.is_empty() => id.clone(),
            [_] => first.title_text.clone(),
            _ => "Overview".to_owned(),
        };
        let bounded = match root {
            Node::Panel(id) => self
                .def
                .panels
                .get(id)
                .is_some_and(|panel| matches!(panel.height.max, Some(toml::Value::Integer(_)))),
            _ => built.iter().all(|built| !built.fill),
        };
        let rows = bounded.then(|| built.iter().map(Built::want).fold(0, u16::saturating_add));
        Some(StackPane {
            panels,
            label,
            rows,
        })
    }

    /// Swaps in a new valid definition (hot reload).
    pub fn set_definition(&mut self, def: Definition) {
        self.def = def;
        self.badge = None;
        self.exprs.get_mut().clear();
    }

    pub fn set_data(&mut self, id: &str, data: SourceData) {
        self.data.insert(id.to_owned(), data);
    }

    pub fn data(&self, id: &str) -> Option<&SourceData> {
        self.data.get(id)
    }

    pub fn data_mut(&mut self, id: &str) -> Option<&mut SourceData> {
        self.data.get_mut(id)
    }

    /// Drops the toast once its time is up; `true` when one went.
    pub fn expire_toast(&mut self, now: u64) -> bool {
        let gone = self.toast.as_ref().is_some_and(|(_, until)| now >= *until);
        if gone {
            self.toast = None;
        }
        gone
    }

    /// Source ids (`builtin:x`, `command:y`) the current view shows, for the scheduler.
    pub fn sources(&self, width: u16, height: u16) -> Vec<String> {
        let mut ids = Vec::new();
        let mut add = |id: String| {
            if !ids.contains(&id) {
                ids.push(id);
            }
        };
        for panel in self.visible(width, height) {
            panel.source.iter().cloned().for_each(&mut add);
            panel
                .buttons
                .iter()
                .filter_map(|button| button.source.clone())
                .for_each(&mut add);
            if let Some(items) = &panel.button_items {
                add(items.source.clone());
            }
            for text in panel_texts(panel) {
                source_refs(text)
                    .into_iter()
                    .for_each(|id| add(format!("builtin:{id}")));
            }
        }
        for text in self.view_texts() {
            for id in source_refs(text) {
                add(format!("builtin:{id}"));
            }
        }
        ids
    }

    /// Whether the view at this size shows text that changes with the clock alone (`ago`, `in`,
    /// `reset`, `now`, meters), so it needs a frame each second.
    pub fn ticks(&self, width: u16, height: u16) -> bool {
        let moves = |format: &str| Format::TICKING.contains(&format);
        self.view_texts().into_iter().any(Template::ticks)
            || self.visible(width, height).into_iter().any(|panel| {
                panel.widget == "meter"
                    || panel_texts(panel).into_iter().any(Template::ticks)
                    || panel
                        .columns
                        .iter()
                        .any(|column| column.format.as_deref().is_some_and(moves))
                    || panel.filter.as_deref().is_some_and(|f| f.contains("now"))
                    || panel.button_items.as_ref().is_some_and(|items| {
                        [&items.key, &items.label]
                            .into_iter()
                            .chain(items.kind.as_ref())
                            .any(|text| Template::ticks(text))
                            || items
                                .filter
                                .as_deref()
                                .is_some_and(|f| f.contains("now") || Template::ticks(f))
                    })
                    || (panel.widget == "kv"
                        && self.panel_data(panel).is_some_and(|data| {
                            data.items.iter().any(|row| {
                                row.get("format").and_then(Value::as_str).is_some_and(moves)
                            })
                        }))
            })
    }

    /// The templates of the view's header and footer.
    fn view_texts(&self) -> Vec<&str> {
        let Some(view) = self
            .def
            .views
            .get(&self.view)
            .filter(|_| self.solo.is_none())
        else {
            return Vec::new();
        };
        [&view.header.left, &view.header.right]
            .into_iter()
            .chain(view.footer.as_ref())
            .flat_map(|s| s.parts().into_iter().map(|(t, _)| t))
            .collect()
    }

    /// The panels the view shows at this size, sections included, in layout order.
    fn visible(&self, width: u16, height: u16) -> Vec<&Panel> {
        let Some(root) = self.root(width, height) else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        Definitions::panel_ids(root, &mut ids);
        let mut panels = Vec::new();
        let mut i = 0;
        while i < ids.len() {
            if let Some(panel) = self.def.panels.get(&ids[i]) {
                for section in &panel.sections {
                    if !ids.contains(section) {
                        ids.push(section.clone());
                    }
                }
                panels.push(panel);
            }
            i += 1;
        }
        panels
    }

    fn framed(&self) -> bool {
        self.def
            .views
            .get(&self.view)
            .is_some_and(|v| v.frame.as_deref() == Some("rounded"))
    }

    fn root(&self, width: u16, height: u16) -> Option<&Node> {
        if let Some(solo) = &self.solo {
            return Some(solo);
        }
        let view = self.def.views.get(&self.view)?;
        let vars = Screen {
            width,
            height,
            need: 0,
        };
        view.layouts
            .iter()
            .find(|rule| self.holds_expr(&rule.when, &vars))
            .map(|rule| &rule.root)
    }

    /// `text` parsed, once per text; `None` when it does not parse.
    fn expr(&self, text: &str) -> Option<Arc<Expr>> {
        let mut exprs = self.exprs.borrow_mut();
        if let Some(expr) = exprs.get(text) {
            return expr.clone();
        }
        if exprs.len() >= EXPRS_KEPT {
            exprs.clear();
        }
        let expr = Expr::parse(text).ok().map(Arc::new);
        exprs.insert(text.to_owned(), expr.clone());
        expr
    }

    fn holds_expr(&self, text: &str, scope: &dyn Scope) -> bool {
        self.expr(text).is_some_and(|e| e.eval(scope).truthy())
    }

    /// Draws the whole view into `area` and remembers what each key and click does.
    pub fn render(&mut self, area: Rect, buf: &mut Buffer, now: u64) {
        self.bindings.clear();
        self.hits.clear();
        self.lists.clear();
        self.wheel_focus = self.wheel_focus.filter(|&at| self.row_focus == Some(at));
        self.menus.clear();
        self.focusable.clear();
        self.inert.clear();
        if area.width == 0 || area.height == 0 {
            return;
        }
        self.selectable.clear();
        let header = self.header(now);
        let top = u16::from(header.is_some());
        if let Some((left, right)) = header {
            let rw = u16::try_from(right.width())
                .unwrap_or(u16::MAX)
                .min(area.width);
            right.draw(buf, area.x + area.width - rw, area.y, rw, Style::default());
            left.draw(
                buf,
                area.x,
                area.y,
                area.width.saturating_sub(rw + u16::from(rw > 0)),
                Style::default(),
            );
        }
        let footer = self.footer(now);
        let body = Rect::new(
            area.x,
            area.y + top,
            area.width,
            area.height
                .saturating_sub(top + u16::from(footer.is_some())),
        );
        if let Some(footer) = footer {
            footer.draw(
                buf,
                area.x,
                area.y + area.height - 1,
                area.width,
                Style::default(),
            );
        }
        let keys: Vec<(String, Bound)> = self
            .def
            .views
            .get(&self.view)
            .map(|view| {
                let none = SourceData::default();
                view.keys
                    .iter()
                    .filter_map(|(key, spec)| {
                        self.bind(spec, None, &none, now)
                            .map(|bound| (key.clone(), bound))
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.bindings.extend(keys);
        let mut placed: Vec<(Built, Rect)> = Vec::new();
        if let Some(root) = self.root(area.width, area.height) {
            self.place(root, body, now, &mut placed);
        }
        let mut number = 0usize;
        let mut lettered = HashMap::new();
        let placed: Vec<(Built, Rect)> = placed
            .into_iter()
            .enumerate()
            .map(|(index, (built, rect))| {
                let border = built.border.or_else(|| Some(Theme::panel_border(index)));
                (Built { border, ..built }, rect)
            })
            .collect();
        for (built, rect) in &placed {
            self.draw_panel(built, *rect, buf, &mut number, &mut lettered, now);
        }
        if let Some(confirm) = &self.confirm {
            self.choices = Self::draw_confirm(
                &confirm.question,
                self.get_look(),
                self.hover,
                area,
                buf,
                self.images.as_mut(),
            );
        } else if let Some(dropdown) = self.dropdown.as_mut() {
            let data = self.data.get(dropdown.source());
            dropdown.draw(data, area, self.look.icons, buf);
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
        } else if let Some((toast, _)) = self.toast.as_ref().filter(|(_, until)| now < *until) {
            let mut line = Line::new();
            line.push(
                format!(" {toast} "),
                Style::default().fg(Color::Black).bg(Color::Yellow),
            );
            let y = area.y + area.height - 1;
            line.draw(buf, area.x, y, area.width, Style::default());
        }
    }

    /// The view's header line: left (title style by default) and right (dim), with the corner
    /// warning first on the right; none when the view defines no header and nothing is wrong.
    /// Isolated panels draw only the warning.
    fn header(&self, now: u64) -> Option<(Line, Line)> {
        let none = Header::default();
        let view = self
            .def
            .views
            .get(&self.view)
            .filter(|_| self.solo.is_none())
            .map_or(&none, |view| &view.header);
        let badge = self.badge.as_ref().or(self.warning.as_ref());
        let defined = [&view.left, &view.right]
            .into_iter()
            .flat_map(Segments::parts)
            .any(|(text, _)| !text.is_empty());
        if !defined && badge.is_none() {
            return None;
        }
        let vars = self.vars(None, None, now, 0);
        let left = Self::segments(&view.left, &vars, Theme::title());
        let mut right = Line::new();
        if let Some(badge) = badge {
            right.push(format!("⚠ {badge}  "), Theme::warn());
        }
        right
            .spans
            .extend(Self::segments(&view.right, &vars, Theme::dim()).spans);
        Some((left, right))
    }

    /// The view's last line, when it has one; typing a filter shows how to end it instead.
    fn footer(&self, now: u64) -> Option<Line> {
        let view = self
            .def
            .views
            .get(&self.view)
            .filter(|_| self.solo.is_none())?;
        let footer = view.footer.as_ref()?;
        if self.typing {
            let mut line = Line::new();
            line.push(
                format!("type to filter: {}▏ · ⏎ keep · Esc clear", self.filter),
                Theme::dim(),
            );
            return Some(line);
        }
        Some(Self::segments(
            footer,
            &self.vars(None, None, now, 0),
            Theme::dim(),
        ))
    }

    fn get_filter_field(&self) -> Option<String> {
        (self.typing || !self.filter.is_empty()).then(|| {
            let cursor = if self.typing { "▏" } else { "" };
            let room = FILTER_FIELD_WIDTH.saturating_sub(text::width(cursor));
            let tail: Vec<char> = self
                .filter
                .chars()
                .rev()
                .scan(0, |used, c| {
                    *used += UnicodeWidthChar::width(c).unwrap_or(0);
                    (*used <= room).then_some(c)
                })
                .collect();
            let shown: String = tail.into_iter().rev().collect();
            fit(&format!("{shown}{cursor}"), FILTER_FIELD_WIDTH, false)
        })
    }

    /// A style of the definition's `[styles]`.
    fn named_style(&self, name: &str) -> Style {
        self.def
            .styles
            .get(name)
            .map_or_else(Style::default, |spec| Theme::get(spec))
    }

    fn segments(segments: &Segments, vars: &PanelVars<'_>, default: Style) -> Line {
        let mut line = Line::new();
        for (text, style) in segments.parts() {
            let text = Template::render(text, vars);
            if !text.is_empty() {
                line.push(
                    text,
                    style.map_or(default, |rule| Self::cell_style(Some(rule), &Record::new())),
                );
            }
        }
        line
    }

    /// What the keys of the focused zone do (`{keys}` in a view's footer, as in rexomp 0.x).
    fn zone_keys(&self) -> &'static str {
        if self.in_rows {
            "↑↓ move · ⏎ open · Tab next"
        } else {
            "←→ choose · ⏎ press · Tab next"
        }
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
            filter: &self.filter,
            keys: self.zone_keys(),
        }
    }

    /// Lays the node out in `area`: rows split widths, columns share heights by budget.
    fn place(&self, node: &Node, area: Rect, now: u64, out: &mut Vec<(Built, Rect)>) {
        match node {
            Node::Panel(id) => {
                if let Some(mut built) = self.build(id, area.width, now)
                    && !built.hidden
                {
                    built.last = true;
                    out.push((built, area));
                }
            }
            Node::Row { row, .. } => {
                let widths = self.widths(row, area.width, now);
                // Boxes sit side by side; rules need a blank column between them.
                let gap = u16::from(!self.framed());
                let mut x = area.x;
                for (child, width) in row.iter().zip(widths) {
                    if width == 0 {
                        continue;
                    }
                    self.place(child, Rect::new(x, area.y, width, area.height), now, out);
                    // One blank column between columns.
                    x += width + gap;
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
                let mut built = built;
                let rule = |b: &Built| !b.frame && !b.bare;
                let mut above = false;
                for b in built.iter_mut().flatten() {
                    b.gap = u16::from(above && rule(b));
                    above = rule(b);
                }
                let heights = Self::heights(&built, area.height);
                let last = (0..col.len()).rev().find(|i| heights[*i] > 0);
                if let Some(Some(b)) = last.and_then(|i| built.get_mut(i)) {
                    b.last = true;
                }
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
        let gaps = if self.framed() {
            0
        } else {
            children.len().saturating_sub(1) as u16
        };
        let avail = width.saturating_sub(gaps);
        // `need` only feeds `fit`: no throwaway build without one.
        let fits = children
            .iter()
            .any(|child| matches!(Self::size(child), Some(Size::Pct { fit: Some(_), .. })));
        let need = if fits {
            children
                .iter()
                .filter(|child| matches!(Self::size(child), None | Some(Size::Fill(_))))
                .map(|child| self.need(child, now))
                .max()
                .unwrap_or(0)
        } else {
            0
        };
        let mut widths: Vec<Option<u16>> = children
            .iter()
            .map(|child| match Self::size(child) {
                Some(Size::Columns(n)) => Some((*n).min(avail)),
                Some(Size::Pct { pct, min, max, fit }) => {
                    let mut w = u32::from(avail) * u32::from(*pct) / 100;
                    if let Some(fit) = fit
                        && let Some(ExprValue::Num(cap)) = self.expr(fit).map(|expr| {
                            expr.eval(&Screen {
                                width,
                                height: 0,
                                need,
                            })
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

    fn size(node: &Node) -> Option<&Size> {
        match node {
            Node::Row { size, .. } | Node::Col { size, .. } => size.as_ref(),
            Node::Panel(_) => None,
        }
    }

    /// The width that shows every row of the node's panels whole (eclips' `need`).
    fn need(&self, node: &Node, now: u64) -> u16 {
        let mut ids = Vec::new();
        Definitions::panel_ids(node, &mut ids);
        ids.iter()
            .filter_map(|id| self.build_at(id, u16::MAX / 2, now, false, true))
            .map(|built| {
                let rows = if built.need > 0 {
                    built.need
                } else {
                    built
                        .rows
                        .iter()
                        .map(|row| row.line.width())
                        .max()
                        .unwrap_or(0) as u16
                };
                rows + 3 * u16::from(built.number) + 2 * u16::from(built.frame)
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
            let min = (b.min.max(b.chrome() + 1) + b.gap).min(b.want());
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
        self.build_at(id, width, now, false, false)
    }

    /// `nested`: a section inside another panel, at that panel's inner width. `measure`: only
    /// the rows' text matters (for `need`), so rows get no action and the panel no buttons.
    fn build_at(
        &self,
        id: &str,
        width: u16,
        now: u64,
        nested: bool,
        measure: bool,
    ) -> Option<Built> {
        let panel = self.def.panels.get(id)?;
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
        let mut records: Vec<(usize, &Record)> = source.items.iter().enumerate().collect();
        if let Some(filter) = panel
            .filter
            .as_deref()
            .filter(|_| !self.filters_off.contains(id))
            .and_then(|f| self.expr(f))
        {
            records.retain(|(_, row)| filter.eval(&RowScope { row, now }).truthy());
        }
        for key in panel.sort.iter().rev() {
            let desc = key.order.as_deref() == Some("desc");
            records.sort_by(|(_, a), (_, b)| {
                let ordering = compare(a.get(&key.field), b.get(&key.field));
                if desc { ordering.reverse() } else { ordering }
            });
        }
        let hidden = match panel.hide_when.as_deref() {
            Some("empty") => records.is_empty() && source.text.is_none(),
            Some("source_missing") => missing,
            Some("never") | None => false,
            Some(expr) => self.holds_expr(expr, &PanelScope { data: source }),
        };
        let vars = self.vars(Some(source), None, now, width);
        let title_text = Template::render(&panel.title, &vars);
        let title_text = match &panel.icon {
            Some(icon) if self.look.icons && !title_text.is_empty() => {
                format!("{icon} {title_text}")
            }
            _ => title_text,
        };
        let title = {
            let mut line = Line::new();
            line.push(title_text.clone(), Theme::title());
            let rule = usize::from(width).saturating_sub(text::width(&title_text) + 1);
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
                let (rows, header, natural) =
                    self.table(panel, &records, content_width, now, measure);
                need = natural;
                if panel.header_row {
                    let mut line = Line::new();
                    if key_width > 0 {
                        line.push(" ".repeat(usize::from(key_width)), Self::labels_style());
                    }
                    line.spans.extend(header.spans);
                    labels = Some(line);
                }
                rows
            }
            "list" => self.list(panel, &records, source, now, content_width, measure),
            "kv" => self.kv(panel, &unindexed(&records), source, now),
            "meter" => self.meters(&unindexed(&records), content_width, now),
            "sparkline" => Self::sparkline(panel, &unindexed(&records), content_width),
            "text" => Self::text(source, panel, content_width),
            "log" => Self::log(panel, &unindexed(&records)),
            "badges" => Self::badges(panel, &unindexed(&records), content_width),
            "sections" => self.sections(panel, content_width, now, measure),
            _ => Vec::new(),
        };
        let rows = if panel.filterable && !self.filter.is_empty() {
            rows.into_iter()
                .filter(|row| {
                    row.heading
                        || contains_ignore_case(&row.line.plain(), &self.filter)
                        || self.is_kept(panel, row, now)
                })
                .collect()
        } else {
            rows
        };
        // A section's buttons and keys are not drawn: only its rows join the outer panel.
        let chrome = !measure && !nested;
        let keys = panel
            .keys
            .iter()
            .filter(|_| chrome)
            .filter_map(|(key, spec)| {
                self.bind(spec, None, source, now)
                    .map(|bound| (key.clone(), bound))
            })
            .collect();
        let holds = |expr: &str, vars: &PanelVars<'_>| {
            self.holds_expr(&filled(expr, vars), &PanelScope { data: source })
        };
        let kind = |name: Option<String>| {
            name.as_deref()
                .and_then(Theme::button_kind)
                .unwrap_or(BUTTON_KINDS[0].1)
        };
        let mut buttons = panel
            .buttons
            .iter()
            .filter(|_| !measure)
            .filter(|button| button.row || button.when.as_deref().is_none_or(|w| holds(w, &vars)))
            .filter_map(|button| {
                let enabled =
                    !button.row && button.enabled.as_deref().is_none_or(|e| holds(e, &vars));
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
                            now,
                        )
                        .map(Press::Fire),
                };
                press.map(|press| BuiltButton {
                    key: Template::render(&button.key, &vars),
                    label: Template::render(&button.label, &vars),
                    kind: kind(button.kind.as_ref().map(|k| Template::render(k, &vars))),
                    press,
                    enabled,
                    row: button.row.then(|| button.clone()),
                })
            })
            .collect::<Vec<_>>();
        if let Some(items) = panel.button_items.as_ref().filter(|_| chrome) {
            let none = SourceData::default();
            let data = self.data.get(&items.source).unwrap_or(&none);
            let spec = items.spec();
            for row in &data.items {
                let vars = self.vars(Some(data), Some(row), now, width);
                if let Some(filter) = items.filter.as_deref()
                    && !self.holds_expr(&filled(filter, &vars), &RowScope { row, now })
                {
                    continue;
                }
                if let Some(bound) = self.bind(&spec, Some(row), data, now) {
                    buttons.push(BuiltButton {
                        key: Template::render(&items.key, &vars),
                        label: Template::render(&items.label, &vars),
                        kind: kind(items.kind.as_ref().map(|k| Template::render(k, &vars))),
                        press: Press::Fire(bound),
                        enabled: true,
                        row: None,
                    });
                }
            }
        }
        let faces: Vec<Face<'_>> = buttons.iter().map(BuiltButton::face).collect();
        let flush = match &self.solo {
            Some(Node::Panel(solo)) => solo == id,
            Some(Node::Col { col, .. }) => {
                matches!(col.last(), Some(Node::Panel(last)) if last == id)
            }
            _ => false,
        };
        let look = button::settle(self.get_look(), width, &faces);
        let button_height =
            button::get_bar_height(width, look, &faces).saturating_sub(u16::from(flush));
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
            title_text,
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
            rows,
            footer,
            buttons,
            button_height,
            look,
            flush,
            keys,
            row_keys,
            number,
            key_width,
            hidden,
            empty: wrap(
                &Template::render(&panel.empty, &vars),
                usize::from(width.saturating_sub(3)),
            ),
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

    fn is_kept(&self, panel: &Panel, row: &Row, now: u64) -> bool {
        panel
            .keep
            .as_deref()
            .and_then(|keep| self.expr(keep))
            .is_some_and(|keep| {
                row.record
                    .as_ref()
                    .and_then(|at| self.data.get(&*at.source)?.items.get(at.index))
                    .is_some_and(|record| keep.eval(&RowScope { row: record, now }).truthy())
            })
    }

    fn get_section_window(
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

    fn holds(&self, spec: &ActionSpec, row: Option<&Record>, data: &SourceData, now: u64) -> bool {
        spec.when.as_ref().is_none_or(|when| {
            let when = filled(when, &self.vars(Some(data), row, now, 0));
            self.holds_expr(&when, &Either { row, data })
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
    /// The panels of `sections`, one after the other: each one's title as a heading (icon,
    /// bold light magenta), its header, then its rows or its empty text; a blank line between.
    fn sections(&self, panel: &Panel, width: u16, now: u64, measure: bool) -> Vec<Row> {
        let text_row = |line: Line| Row {
            line,
            bound: None,
            keyed: false,
            heading: true,
            record: None,
            icons: Vec::new(),
            window: None,
        };
        let mut rows = Vec::new();
        for id in &panel.sections {
            let Some(sub) = self
                .build_at(id, width, now, true, measure)
                .filter(|b| !b.hidden)
            else {
                continue;
            };
            if !rows.is_empty() {
                rows.push(text_row(Line::new()));
            }
            let mut heading = Line::new();
            let section = self.def.panels.get(id);
            let heading_style = section
                .and_then(|p| p.title_style.as_deref())
                .map_or_else(Theme::section_title, Theme::get);
            let window = section.and_then(|p| self.get_section_window(id, p, &sub, now));
            heading.push(sub.title_text.clone(), heading_style);
            rows.push(Row {
                icons: sub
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
                    .collect(),
                ..text_row(heading)
            });
            for line in sub.header.iter().chain(sub.labels.iter()) {
                rows.push(text_row(line.clone()));
            }
            if sub.rows.is_empty() {
                rows.extend(
                    sub.empty
                        .iter()
                        .filter(|text| !text.is_empty())
                        .map(|text| {
                            let mut line = Line::new();
                            line.push(text.clone(), Theme::dim());
                            text_row(line)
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

    fn labels_style() -> Style {
        Theme::dim().add_modifier(ratatui::style::Modifier::UNDERLINED)
    }

    /// The rows, the column labels at the same widths, and the width that shows every row's
    /// content-sized columns whole plus each `hide_below` column at its threshold.
    fn table(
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
                    rows.push(Row {
                        line,
                        bound: None,
                        keyed: false,
                        heading: true,
                        record: None,
                        icons: Vec::new(),
                        window: None,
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
                line.spans.extend(
                    cells[i][c]
                        .fit(
                            widths[c],
                            right,
                            Self::cell_style(column.style.as_ref(), row),
                        )
                        .spans,
                );
            }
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
            .and_then(|spec| self.bind(spec, Some(row), data, now))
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
                self.bind(&icon.spec(), Some(row), data, now)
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
        // eclips ends a row with a blank column unless a flex column runs to the border.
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

    fn list(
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
                    record: None,
                    icons: Vec::new(),
                    window: None,
                }
            })
            .collect()
    }

    /// eclips' claude meters: a `■` bar of `W − 35` (plus 13 without the reset column under 6),
    /// green under 50%, yellow under 80%, red above.
    /// eclips' meter: ` label(12) bar pct(4) reset(12) `, the bar taking the rest.
    fn meters(&self, records: &[&Record], width: u16, now: u64) -> Vec<Row> {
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
                Row {
                    line,
                    bound: None,
                    keyed: false,
                    heading: false,
                    record: None,
                    icons: Vec::new(),
                    window: None,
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
        line.push(spark, Theme::get("cyan"));
        vec![Row {
            line,
            bound: None,
            keyed: false,
            heading: false,
            record: None,
            icons: Vec::new(),
            window: None,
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
                    record: None,
                    icons: Vec::new(),
                    window: None,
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
                    record: None,
                    icons: Vec::new(),
                    window: None,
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
                    record: None,
                    icons: Vec::new(),
                    window: None,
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
                record: None,
                icons: Vec::new(),
                window: None,
            });
        }
        rows
    }

    fn window_sections<'r>(
        &mut self,
        rows: &'r [Row],
        target: Option<usize>,
        indent: &str,
    ) -> Vec<Shown<'r>> {
        let groups = rows
            .chunk_by(|a, b| a.window == b.window)
            .scan(0, |start, group| {
                let at = *start;
                *start += group.len();
                Some((at, group))
            });
        groups
            .flat_map(|(start, group)| {
                let unfolded =
                    |rows: &'r [Row]| rows.iter().map(|row| (Cow::Borrowed(row), &[][..]));
                let Some(window) = group[0].window.clone() else {
                    return unfolded(group).collect::<Vec<_>>();
                };
                let kept = self.scroll.get(&window.id).copied().unwrap_or(0);
                let index = target
                    .and_then(|target| target.checked_sub(start))
                    .filter(|&index| index < group.len());
                let (offset, show) = if group.len() <= window.cap {
                    (0, group.len())
                } else {
                    let offset = get_section_offset(group.len(), window.cap, kept, index);
                    (offset, window.cap)
                };
                self.scroll.insert(window.id.clone(), offset);
                let marker = |folded: &'r [Row]| {
                    let mut line = Line::new();
                    line.push(
                        format!("{indent}{}", fill_overflow(&window.overflow, folded.len())),
                        Theme::dim(),
                    );
                    let row = Row {
                        line,
                        bound: None,
                        keyed: false,
                        heading: true,
                        record: None,
                        icons: Vec::new(),
                        window: Some(window.clone()),
                    };
                    (Cow::Owned(row), folded)
                };
                let (above, rest) = group.split_at(offset);
                let (shown, below) = rest.split_at(show);
                (!above.is_empty())
                    .then(|| marker(above))
                    .into_iter()
                    .chain(unfolded(shown))
                    .chain((!below.is_empty()).then(|| marker(below)))
                    .collect()
            })
            .collect()
    }

    fn draw_panel(
        &mut self,
        built: &Built,
        rect: Rect,
        buf: &mut Buffer,
        number: &mut usize,
        lettered: &mut HashMap<char, usize>,
        now: u64,
    ) {
        let (mut x, mut w) = (rect.x, rect.width);
        let mut y = rect.y + built.gap;
        let mut bottom = rect.y + rect.height;
        let mut footer = built.footer.as_ref();
        if built.frame && rect.height >= 2 && rect.width >= 4 {
            Self::frame(built, rect, buf);
            (x, w, bottom, footer) = (x + 1, w - 2, bottom - 1, None);
            y += 1;
        } else if !built.bare {
            built.title.draw(buf, x, y, w, Style::default());
            y += 1;
        }
        if let Some(header) = &built.header
            && y < bottom
        {
            header.draw(buf, x, y, w, Style::default());
            y += 1;
        }
        if let Some(labels) = &built.labels
            && y < bottom
        {
            labels.draw(buf, x, y, w, Self::labels_style());
            y += 1;
        }
        let indent = "   ";
        let tail = u16::from(footer.is_some()) + built.button_height;
        let room = bottom.saturating_sub(y).saturating_sub(tail);
        self.lists
            .push((Rect::new(x, y, w, room), built.id.clone()));
        let still = self.wheel_focus.is_some();
        let first = self.selectable.len();
        let focus = self.row_focus.and_then(|focus| focus.checked_sub(first));
        let target = focus
            .and_then(|n| {
                built
                    .rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| row.bound.is_some())
                    .nth(n)
            })
            .map(|(index, _)| index);
        let rows = self.window_sections(&built.rows, target.filter(|_| !still), indent);
        let overflowing: HashSet<&str> = rows
            .iter()
            .filter(|(_, folded)| !folded.is_empty())
            .filter_map(|(row, _)| row.window.as_ref())
            .map(|window| window.id.as_str())
            .collect();
        if rows.is_empty() && built.buttons.is_empty() && room > 0 {
            let shown = built.empty.len().min(usize::from(room));
            for text in built.empty[..shown - 1]
                .iter()
                .cloned()
                .chain(std::iter::once(built.empty[shown - 1..].join(" ")))
            {
                Line::new()
                    .push(format!("{indent}{text}"), Theme::dim())
                    .draw(buf, x, y, w, Style::default());
                y += 1;
            }
        }
        let target = focus.and_then(|n| {
            rows.iter()
                .enumerate()
                .flat_map(|(index, shown)| get_bounds(shown).map(move |_| index))
                .nth(n)
        });
        let kept = self.scroll.get(&built.id).copied().unwrap_or(0);
        let (offset, show) = get_window(
            rows.len(),
            usize::from(room),
            kept,
            target.filter(|_| !still),
        );
        self.scroll.insert(built.id.clone(), offset);
        let marker = |hidden: usize| format!("{indent}{}", fill_overflow(&built.overflow, hidden));
        let focused = target
            .and_then(|index| rows.get(index))
            .and_then(|(row, _)| row.record.as_ref());
        if offset > 0 && y < bottom.saturating_sub(tail) {
            Line::new()
                .push(marker(offset), Theme::dim())
                .draw(buf, x, y, w, Style::default());
            y += 1;
        }
        self.selectable
            .extend(rows[..offset].iter().flat_map(get_bounds).cloned());
        for (row, folded) in rows.iter().skip(offset).take(show) {
            if let Some(window) = row
                .window
                .as_ref()
                .filter(|window| overflowing.contains(window.id.as_str()))
            {
                self.lists.push((Rect::new(x, y, w, 1), window.id.clone()));
            }
            self.selectable
                .extend(folded.iter().filter_map(|row| row.bound.clone()));
            let mut line = Line::new();
            let letter = Self::key_letter(&built.row_keys);
            if built.number || letter.is_some() {
                let key = if row.keyed && !row.heading {
                    match letter {
                        Some(letter) if row.bound.is_some() => {
                            let n = lettered.entry(letter).or_default();
                            *n += 1;
                            (*n <= 9).then(|| format!("{letter}{n}"))
                        }
                        Some(_) => None,
                        None => {
                            *number += 1;
                            (*number <= 9).then(|| number.to_string())
                        }
                    }
                } else {
                    None
                };
                match letter {
                    // eclips: ` d1 ` before a deploy todo, nothing before other lines.
                    Some(_) if built.key_width == 0 => {
                        if let Some(key) = &key {
                            line.push(format!(" {key} "), Theme::get("cyan"));
                        }
                    }
                    Some(_) => {
                        let label = key.as_deref().unwrap_or_default();
                        line.push(format!(" {label:<2} "), Theme::get("cyan"));
                    }
                    None => {
                        let label = key.clone().unwrap_or_default();
                        line.push(fit(&label, 2, true), Theme::dim())
                            .push(" ", Style::default());
                    }
                }
                if let (Some(key), Some(bound)) = (key, &row.bound) {
                    self.bindings.insert(key, bound.clone());
                }
            }
            line.spans.extend(row.line.spans.iter().cloned());
            let compact = Look {
                compact: Compact::Always,
                ..self.get_look()
            };
            let icons: Vec<(String, Style, &BuiltIcon)> = row
                .icons
                .iter()
                .map(|icon| {
                    let face = icon.face();
                    let (red, green, blue) = icon.kind.rgb;
                    let text = if icon.label.is_empty() {
                        format!(" {} ", face.glyph(self.look))
                    } else {
                        let width = button::place(Rect::new(0, 0, u16::MAX, 1), compact, &[face])
                            [0]
                        .map_or(0, |rect| rect.width);
                        " ".repeat(usize::from(width) + 1)
                    };
                    (
                        text,
                        Style::default().fg(Color::Rgb(red, green, blue)),
                        icon,
                    )
                })
                .collect();
            let room = usize::from(w)
                .saturating_sub(icons.iter().map(|(glyph, _, _)| text::width(glyph)).sum());
            let mut line = if !icons.is_empty() && line.width() > room {
                line.fit(room, false, Style::default())
            } else {
                line
            };
            let text_end = x.saturating_add(u16::try_from(line.width()).unwrap_or(u16::MAX));
            let icon_areas: Vec<(Rect, &BuiltIcon)> = icons
                .iter()
                .scan(text_end, |at, (glyph, _, icon)| {
                    let width = u16::try_from(text::width(glyph)).unwrap_or(u16::MAX);
                    let area = if icon.label.is_empty() {
                        Rect::new(*at, y, width, 1)
                    } else {
                        Rect::new(at.saturating_add(1), y, width.saturating_sub(1), 1)
                    };
                    *at = at.saturating_add(width);
                    Some((area, *icon))
                })
                .collect();
            line.spans.extend(
                icons
                    .iter()
                    .map(|(glyph, style, _)| (glyph.clone(), *style)),
            );
            line.draw(buf, x, y, w, Style::default());
            let covered = self.covered();
            let field = self.typing || !self.filter.is_empty();
            icon_areas
                .iter()
                .filter(|(_, icon)| !icon.label.is_empty())
                .for_each(|(area, icon)| {
                    if field && icon.bound.request == Request::StartFilter {
                        button::draw_field(buf, *area, &icon.face(), compact);
                        return;
                    }
                    let state = State {
                        hover: !covered && covers(*area, self.hover),
                        pressed: covers(*area, self.pressed),
                        ..State::default()
                    };
                    button::paint(
                        buf,
                        *area,
                        &icon.face(),
                        compact,
                        state,
                        self.images.as_mut(),
                    );
                });
            let hovered_icon = icon_areas
                .iter()
                .filter(|(_, icon)| icon.label.is_empty())
                .map(|(area, _)| *area)
                .find(|area| !self.covered() && covers(*area, self.hover));
            if row.bound.is_some() && self.row_focus == Some(self.selectable.len()) {
                self.bindings.extend(
                    row.icons
                        .iter()
                        .map(|icon| (icon.key.clone(), icon.bound.clone())),
                );
            }
            self.hits.extend(icon_areas.iter().map(|(area, icon)| Hit {
                area: *area,
                bound: icon.bound.clone(),
                row: None,
            }));
            if let Some(bound) = &row.bound {
                let area = Rect::new(x, y, w, 1);
                let name = if self.row_focus == Some(self.selectable.len()) {
                    Some(if self.in_rows {
                        "selected"
                    } else {
                        "selected_inactive"
                    })
                } else {
                    (!self.covered() && covers(area, self.hover) && hovered_icon.is_none())
                        .then_some("hovered")
                };
                if let Some(name) = name {
                    buf.set_style(area, self.named_style(name));
                }
                self.hits.push(Hit {
                    area,
                    bound: bound.clone(),
                    row: Some(self.selectable.len()),
                });
                self.selectable.push(bound.clone());
            }
            if let Some(area) = hovered_icon {
                buf.set_style(area, self.named_style("hovered"));
            }
            y += 1;
        }
        self.selectable
            .extend(rows[offset + show..].iter().flat_map(get_bounds).cloned());
        if offset + show < rows.len() && y < bottom.saturating_sub(tail) {
            Line::new()
                .push(marker(rows.len() - offset - show), Theme::dim())
                .draw(buf, x, y, w, Style::default());
        }
        let none = SourceData::default();
        let data = self
            .def
            .panels
            .get(&built.id)
            .and_then(|panel| self.panel_data(panel))
            .unwrap_or(&none);
        let focused = focused.and_then(|at| self.data.get(&*at.source)?.items.get(at.index));
        let buttons: Vec<BuiltButton> = built
            .buttons
            .iter()
            .filter_map(|b| match &b.row {
                Some(button) => self.bind_row_button(b, button, focused, data, now),
                None => Some(b.clone()),
            })
            .collect();
        let faces: Vec<Face<'_>> = buttons.iter().map(BuiltButton::face).collect();
        let trim = u16::from(built.flush);
        let top = bottom.saturating_sub(
            u16::from(footer.is_some())
                + button::get_bar_height(w, built.look, &faces).saturating_sub(trim),
        );
        if let Some(footer) = footer
            && top < bottom
        {
            footer.draw(buf, x, top, w, Style::default());
        }
        let y = top + u16::from(footer.is_some());
        if !buttons.is_empty() && y < bottom {
            let area = button::get_bar_area(Rect::new(x, y, w, bottom - y + trim));
            let inside = |rect: Rect, at: Option<(u16, u16)>| {
                at.is_some_and(|(px, py)| {
                    px >= rect.x && px < rect.right() && py >= rect.y && py < rect.bottom()
                })
            };
            let placed = button::place(area, built.look, &faces);
            button::draw_separators(buf, built.look, &placed);
            for ((b, face), rect) in buttons.iter().zip(&faces).zip(placed) {
                let Some(rect) = rect else { continue };
                let index = self.focusable.len();
                let firing = matches!(b.press, Press::Fire(_));
                let state = State {
                    hover: b.enabled && inside(rect, self.hover),
                    selected: b.enabled && firing && !self.in_rows && self.focus == Some(index),
                    pressed: b.enabled && inside(rect, self.pressed),
                    disabled: !b.enabled,
                };
                button::paint(buf, rect, face, built.look, state, self.images.as_mut());
                if !b.enabled {
                    self.inert.push(b.key.clone());
                }
                match (&b.press, b.enabled) {
                    (Press::Fire(bound), true) => {
                        self.focusable.push(bound.clone());
                        self.hits.push(Hit {
                            area: rect,
                            bound: bound.clone(),
                            row: None,
                        });
                        self.bindings.insert(b.key.clone(), bound.clone());
                    }
                    (Press::Open(source), true) => self
                        .menus
                        .push((b.key.clone(), Dropdown::new(source, &b.label, rect))),
                    (_, false) => {}
                }
            }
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

    fn bind_row_button(
        &self,
        built: &BuiltButton,
        button: &Button,
        row: Option<&Record>,
        data: &SourceData,
        now: u64,
    ) -> Option<BuiltButton> {
        let vars = self.vars(Some(data), row, now, 0);
        let holds = |expr: Option<&str>| {
            expr.is_none_or(|e| self.holds_expr(&filled(e, &vars), &Either { row, data }))
        };
        let inactive = BuiltButton {
            enabled: false,
            ..built.clone()
        };
        holds(button.when.as_deref()).then(|| {
            let spec = ActionSpec {
                when: None,
                ..button.spec()
            };
            row.and_then(|row| self.bind(&spec, Some(row), data, now))
                .map_or(inactive, |bound| BuiltButton {
                    label: Template::render(&button.label, &vars),
                    press: Press::Fire(bound),
                    enabled: holds(button.enabled.as_deref()),
                    ..built.clone()
                })
        })
    }

    /// btop's box: `╭─title ──╮`, `│` down both sides, and `╰─ hint footer ──╯` (eclips).
    fn frame(built: &Built, rect: Rect, buf: &mut Buffer) {
        let border = built.border.unwrap_or_else(Theme::border);
        let (x, w) = (rect.x, usize::from(rect.width));
        let last_y = rect.y + rect.height - 1;
        let title = text::cut(&built.title_text, w.saturating_sub(4));
        let mut top = Line::new();
        top.push("╭─", border)
            .push(format!("{title} "), built.title_style)
            .push(
                format!(
                    "{}╮",
                    "─".repeat(w.saturating_sub(3 + text::width(&title) + 1))
                ),
                border,
            );
        top.draw(buf, x, rect.y, rect.width, Style::default());
        for y in rect.y + 1..last_y {
            Line::new()
                .push("│", border)
                .draw(buf, x, y, 1, Style::default());
            Line::new()
                .push("│", border)
                .draw(buf, x + rect.width - 1, y, 1, Style::default());
        }
        let hint = built
            .hint
            .as_deref()
            .filter(|h| built.last && !h.is_empty());
        let footer = built
            .footer
            .as_ref()
            .map(|f| f.plain().trim().to_owned())
            .filter(|f| !f.is_empty());
        let mut bottom = Line::new();
        bottom.push("╰─", border);
        let room = w.saturating_sub(5);
        let mut used = 0;
        if hint.is_some() || footer.is_some() {
            bottom.push(" ", Theme::dim());
            if let Some(hint) = hint {
                let hint = text::cut(hint, room);
                used += text::width(&hint);
                bottom.push(hint, Theme::get("cyan"));
            }
            if let Some(footer) = footer {
                let sep = if used > 0 { " " } else { "" };
                let footer = text::cut(&format!("{sep}{footer}"), room.saturating_sub(used));
                used += text::width(&footer);
                bottom.push(footer, Theme::dim());
            }
            bottom.push(" ", Theme::dim());
            used += 2;
        }
        bottom.push(
            format!("{}╯", "─".repeat(w.saturating_sub(3 + used))),
            border,
        );
        bottom.draw(buf, x, last_y, rect.width, Style::default());
    }

    fn draw_confirm(
        question: &str,
        look: Look,
        hover: Option<(u16, u16)>,
        area: Rect,
        buf: &mut Buffer,
        mut images: Option<&mut Images>,
    ) -> [Rect; 2] {
        let [column] = Layout::horizontal([Constraint::Percentage(80)])
            .flex(Flex::Center)
            .areas(area);
        let text_width = usize::from(column.width.saturating_sub(4).max(1));
        let text_rows =
            u16::try_from(question.chars().count().div_ceil(text_width).max(1)).unwrap_or(u16::MAX);
        let choices = [(0, "y", "Yes", "finish"), (1, "n", "No", "close")];
        let faces = choices.map(|(_, key, label, kind)| Face {
            key,
            label,
            kind: Theme::button_kind(kind).unwrap_or(crate::theme::BUTTON_KINDS[0].1),
        });
        let bar_height = button::get_bar_height(column.width.saturating_sub(2), look, &faces);
        let [modal] = Layout::vertical([Constraint::Length(
            text_rows.saturating_add(bar_height).saturating_add(3),
        )])
        .flex(Flex::Center)
        .areas(column);
        Clear.render(modal, buf);
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Theme::warn())
            .title(" Confirm ");
        let inner = block.inner(modal);
        block.render(modal, buf);
        Paragraph::new(question)
            .alignment(Alignment::Center)
            .wrap(Wrap { trim: true })
            .render(
                Rect {
                    x: inner.x.saturating_add(1),
                    y: inner.y.saturating_add(1),
                    width: inner.width.saturating_sub(2),
                    height: inner.height.saturating_sub(1),
                },
                buf,
            );
        let bar = button::get_bar_area(Rect {
            y: inner.bottom().saturating_sub(bar_height).max(inner.y),
            height: inner.height.min(bar_height),
            ..inner
        });
        let placed = button::place(bar, look, &faces);
        let rects = match (
            placed.first().copied().flatten(),
            placed.get(1).copied().flatten(),
        ) {
            (Some(yes), Some(no)) if yes.y == no.y => {
                let free = bar.width.saturating_sub(yes.width.saturating_add(no.width));
                let yes = Rect {
                    x: bar.x.saturating_add(free / 4),
                    ..yes
                };
                [
                    Some(yes),
                    Some(Rect {
                        x: yes.right().saturating_add(free / 2),
                        ..no
                    }),
                ]
            }
            (yes, no) => [yes, no],
        };
        choices.map(|(index, ..)| {
            let rect = rects.get(index).copied().flatten().unwrap_or_default();
            let state = State {
                hover: covers(rect, hover),
                ..State::default()
            };
            if !rect.is_empty() {
                button::paint(buf, rect, &faces[index], look, state, images.as_deref_mut());
            }
            rect
        })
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
        if let Some(dropdown) = self.dropdown.as_mut() {
            let step = dropdown.key(key, self.data.get(dropdown.source()));
            return self.follow(step);
        }
        if let Some(confirm) = self.confirm.take() {
            return match key {
                "y" | "Y" => self.apply_local(confirm.bound.request),
                "n" | "N" | "Esc" | "Enter" => None,
                _ => {
                    self.confirm = Some(confirm);
                    None
                }
            };
        }
        if self.help {
            self.help = false;
            return None;
        }
        if key == "?" {
            self.help = true;
            return None;
        }
        if self.typing {
            match key {
                "Esc" => {
                    self.filter.clear();
                    self.typing = false;
                }
                "Enter" => self.typing = false,
                "Backspace" => {
                    self.filter.pop();
                }
                key if key.chars().count() == 1 => self.filter.push_str(key),
                _ => {}
            }
            return None;
        }
        if key == "/" && self.filterable() {
            return self.apply_local(Request::StartFilter);
        }
        if key == "Esc" {
            self.filter.clear();
            self.focus = None;
            self.row_focus = None;
            self.last_click = None;
            self.in_rows = false;
            return None;
        }
        if matches!(key, "Tab" | "BackTab") && !self.selectable.is_empty() {
            self.in_rows = !self.in_rows || self.focusable.is_empty();
            let at = if self.in_rows {
                &mut self.row_focus
            } else {
                &mut self.focus
            };
            at.get_or_insert(0);
            return None;
        }
        let (zone, at) = if self.in_rows {
            (self.selectable.len(), &mut self.row_focus)
        } else {
            (self.focusable.len(), &mut self.focus)
        };
        let forward = match (self.in_rows, key) {
            (false, "Right") | (true, "Down") => Some(true),
            (false, "Left") | (true, "Up") => Some(false),
            _ => None,
        };
        if let Some(forward) = forward
            && zone > 0
        {
            *at = Some(match (*at, forward) {
                (None, true) => 0,
                (None, false) => zone - 1,
                (Some(index), true) => (index + 1) % zone,
                (Some(index), false) => (index + zone - 1) % zone,
            });
            return None;
        }
        if key == "Enter" {
            let (index, pool) = if self.in_rows {
                (self.row_focus, &self.selectable)
            } else {
                (self.focus, &self.focusable)
            };
            if let Some(bound) = index.and_then(|index| pool.get(index)).cloned() {
                return self.fire(bound);
            }
        }
        if self.inert.iter().any(|k| k == key) && !self.bindings.contains_key(key) {
            return None;
        }
        if key == "e" && !self.bindings.contains_key("e") {
            return Some(Request::EditDashboard);
        }
        let key = if let Some(letter) = self.pending.take() {
            format!("{letter}{key}")
        } else if !self.bindings.contains_key(key)
            && self.bindings.keys().any(|k| {
                k.strip_prefix(key)
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
            && Self::key_letter(key).is_some()
        {
            self.pending = Some(key.to_owned());
            return None;
        } else {
            key.to_owned()
        };
        if let Some((_, dropdown)) = self.menus.iter().find(|(k, _)| *k == key) {
            self.dropdown = Some(dropdown.clone());
            return None;
        }
        let bound = self.bindings.get(&key)?.clone();
        self.fire(bound)
    }

    /// Whether the view shows a panel with a `/` filter.
    fn filterable(&self) -> bool {
        self.visible(u16::MAX, u16::MAX)
            .into_iter()
            .any(|panel| panel.filterable)
    }

    /// The left button goes down: the button under it shows pressed until it comes up.
    pub fn press(&mut self, x: u16, y: u16) {
        self.pressed = Some((x, y));
    }

    /// The left button comes up: a click when it is still on what it went down on.
    pub fn release(&mut self, x: u16, y: u16, now: u64) -> Option<Request> {
        let down = self.pressed.take()?;
        let is_held_on = |area: Rect| covers(area, Some(down)) && covers(area, Some((x, y)));
        let same = if let Some(dropdown) = &self.dropdown {
            dropdown.is_click(down, (x, y))
        } else if self.confirm.is_some() {
            self.choices.iter().copied().any(is_held_on)
        } else {
            self.hits.iter().any(|hit| is_held_on(hit.area))
                || self.menus.iter().any(|(_, menu)| is_held_on(menu.anchor()))
        };
        if same { self.click(x, y, now) } else { None }
    }

    /// A left click at a cell.
    pub fn click(&mut self, x: u16, y: u16, now: u64) -> Option<Request> {
        self.toast = None;
        if let Some(dropdown) = &self.dropdown {
            let step = dropdown.click((x, y), self.data.get(dropdown.source()));
            return self.follow(step);
        }
        if self.confirm.is_some() {
            let [yes, no] = self.choices;
            if covers(yes, Some((x, y))) {
                return self
                    .confirm
                    .take()
                    .and_then(|confirm| self.apply_local(confirm.bound.request));
            }
            if covers(no, Some((x, y))) {
                self.confirm = None;
            }
            return None;
        }
        if let Some((_, dropdown)) = self
            .menus
            .iter()
            .find(|(_, menu)| covers(menu.anchor(), Some((x, y))))
        {
            self.dropdown = Some(dropdown.clone());
            return None;
        }
        let zone = self
            .hits
            .iter()
            .find(|hit| {
                x >= hit.area.x
                    && x < hit.area.x + hit.area.width
                    && y >= hit.area.y
                    && y < hit.area.y + hit.area.height
            })?
            .clone();
        match zone.row {
            Some(row) => self.select_row(row, zone.bound, now),
            None => self.fire(zone.bound),
        }
    }

    fn select_row(&mut self, row: usize, bound: Bound, now: u64) -> Option<Request> {
        let twice = self.last_click.is_some_and(|(at, previous)| {
            previous == row && now.saturating_sub(at) < DOUBLE_CLICK_MS
        });
        self.in_rows = true;
        self.row_focus = Some(row);
        self.last_click = (!twice).then_some((now, row));
        twice.then(|| self.fire(bound)).flatten()
    }

    pub fn scroll(&mut self, column: u16, row: u16, step: isize) {
        let Some(id) = self
            .lists
            .iter()
            .rev()
            .find(|(area, _)| !self.covered() && covers(*area, Some((column, row))))
            .map(|(_, id)| id.clone())
        else {
            return;
        };
        let offset = self.scroll.entry(id).or_default();
        *offset = offset.saturating_add_signed(step);
        self.wheel_focus = self.row_focus;
    }

    fn covered(&self) -> bool {
        self.confirm.is_some() || self.help || self.dropdown.is_some()
    }

    pub fn has_pointer_target(&self) -> bool {
        if self.confirm.is_some() {
            return self.choices.iter().any(|area| covers(*area, self.hover));
        }
        if let Some(dropdown) = &self.dropdown {
            return dropdown.has_row_at(self.hover);
        }
        !self.covered()
            && (self.hits.iter().any(|zone| covers(zone.area, self.hover))
                || self
                    .menus
                    .iter()
                    .any(|(_, menu)| covers(menu.anchor(), self.hover)))
    }

    pub fn track_pointer(&mut self) -> Option<bool> {
        let over = self.has_pointer_target();
        if over == self.pointing {
            return None;
        }
        self.pointing = over;
        Some(over)
    }

    fn fire(&mut self, bound: Bound) -> Option<Request> {
        match bound.confirm.clone() {
            Some(question) => {
                self.confirm = Some(Confirm { question, bound });
                None
            }
            None => self.apply_local(bound.request),
        }
    }

    fn apply_local(&mut self, request: Request) -> Option<Request> {
        match request {
            Request::ToggleFilter(id) => {
                if !self.filters_off.remove(&id) {
                    self.filters_off.insert(id);
                }
                None
            }
            Request::StartFilter => {
                self.typing = true;
                None
            }
            request => Some(request),
        }
    }

    fn follow(&mut self, step: Step) -> Option<Request> {
        match step {
            Step::Stay => None,
            Step::Close(request) => {
                self.dropdown = None;
                request
            }
        }
    }
}

pub(crate) fn covers(area: Rect, at: Option<(u16, u16)>) -> bool {
    at.is_some_and(|(x, y)| x >= area.x && x < area.right() && y >= area.y && y < area.bottom())
}

type Shown<'r> = (Cow<'r, Row>, &'r [Row]);

fn get_bounds<'r>((row, folded): &'r Shown<'_>) -> impl Iterator<Item = &'r Bound> {
    folded
        .iter()
        .chain([row.as_ref()])
        .filter_map(|row| row.bound.as_ref())
}

fn get_window(len: usize, lines: usize, kept: usize, target: Option<usize>) -> (usize, usize) {
    let visible = |offset: usize| {
        let avail = lines.saturating_sub(usize::from(offset > 0));
        if offset + avail >= len {
            len - offset
        } else {
            avail.saturating_sub(1)
        }
    };
    if len <= lines {
        return (0, len);
    }
    let last = (len + 1).saturating_sub(lines).min(len);
    let kept = kept.min(last);
    let offset = match target {
        Some(index) if index < kept => index,
        Some(index) => (kept..=last)
            .find(|&offset| index < offset + visible(offset))
            .unwrap_or(last),
        None => kept,
    };
    (offset, visible(offset))
}

fn get_section_offset(len: usize, cap: usize, kept: usize, target: Option<usize>) -> usize {
    let kept = kept.min(len - cap);
    match target {
        Some(index) if index < kept => index,
        Some(index) if index >= kept + cap => index + 1 - cap,
        _ => kept,
    }
}

fn fill_overflow(template: &str, hidden: usize) -> String {
    template.replace("{hidden}", &hidden.to_string())
}

fn contains_ignore_case(text: &str, filter: &str) -> bool {
    text.to_lowercase().contains(&filter.to_lowercase())
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    let mut fresh = true;
    for word in text.split(' ') {
        if !line.is_empty() && text::width(&line) + 1 + text::width(word) > width {
            out.push(std::mem::take(&mut line));
            fresh = true;
        }
        if !fresh {
            line.push(' ');
        }
        line.push_str(word);
        fresh = false;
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

/// `text` with its templates filled; borrowed when it has none.
fn filled<'t>(text: &'t str, vars: &PanelVars<'_>) -> Cow<'t, str> {
    if text.contains('{') {
        Cow::Owned(Template::render(text, vars))
    } else {
        Cow::Borrowed(text)
    }
}

fn unindexed<'r>(records: &[(usize, &'r Record)]) -> Vec<&'r Record> {
    records.iter().map(|(_, row)| *row).collect()
}

/// The ids named by `{source:<id>…}` in a template.
/// Every template of a panel, for the sources they name.
fn panel_texts(panel: &Panel) -> Vec<&str> {
    let mut texts: Vec<&str> = vec![panel.title.as_str(), panel.empty.as_str()];
    texts.extend(panel.header.as_deref());
    texts.extend(panel.footer.as_deref());
    texts.extend(panel.hint.as_deref());
    texts.extend(panel.line.as_deref());
    texts.extend(
        panel
            .columns
            .iter()
            .flat_map(|c| c.parts.iter().map(|p| p.text.as_str())),
    );
    for button in &panel.buttons {
        texts.extend([button.label.as_str(), button.key.as_str()]);
        texts.extend(button.kind.as_deref());
        texts.extend(button.target.as_deref());
        texts.extend(button.text.as_deref());
        texts.extend(button.when.as_deref());
        texts.extend(button.enabled.as_deref());
        texts.extend(button.command.iter().map(String::as_str));
    }
    texts
}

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
        lookup_record(self.row, path).map_or(ExprValue::Null, |value| to_expr(&value))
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
            _ => path
                .strip_prefix("meta.")
                .and_then(|p| lookup_record(&self.data.meta, p))
                .map_or(ExprValue::Null, |value| to_expr(&value)),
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
            && let Some(value) = lookup_record(row, path.strip_prefix("row.").unwrap_or(path))
        {
            return to_expr(&value);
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
    filter: &'a str,
    keys: &'static str,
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
            return data.value_at(inner);
        }
        match path {
            "project" => return Value::String(self.project.to_owned()),
            "now" => return Value::from(self.now),
            "width" => return Value::from(self.width),
            "hidden" => return Value::from(self.hidden),
            "filter" => return Value::String(self.filter.to_owned()),
            "keys" => return Value::String(self.keys.to_owned()),
            _ => {}
        }
        if let Some(row) = self.row
            && let Some(value) = lookup_record(row, path.strip_prefix("row.").unwrap_or(path))
        {
            return value.into_owned();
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
                .and_then(|p| lookup_record(&data.meta, p))
                .map_or(Value::Null, Cow::into_owned),
        }
    }

    fn now(&self) -> u64 {
        self.now
    }
}

impl Vars for Map<String, Value> {
    fn value(&self, path: &str) -> Value {
        lookup_record(self, path).map_or(Value::Null, Cow::into_owned)
    }

    fn now(&self) -> u64 {
        0
    }
}

#[cfg(test)]
mod tests;
