//! The dashboard model: one generic renderer for every panel of a definition (§17.1, §18). It
//! knows widgets, sources, layouts and actions, and nothing about rexompTabs or deploys: those are
//! entries of the default definition.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use rexomp_domain::expr::{Expr, Scope};
use serde_json::Value;

use crate::button::images::Images;
use crate::button::{self, Compact, Face, Look};
use crate::data::{Record, SourceData};
use crate::def::{Button, Card, Definition, Definitions, Node, Panel};
use crate::dropdown::Dropdown;
use crate::format::{Format, Template};
use crate::text::{self, Line};
use crate::theme::ButtonKind;

mod build;
mod draw;
mod input;
mod layout;
mod scope;
mod view;
mod widgets;

use scope::{PanelVars, Screen};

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
        zoom: bool,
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
    /// Ends the band (`q` in the Work pane).
    Quit,
    ThenQuit(Box<Request>),
    ToggleFilter(String),
    StartFilter,
    /// Nothing to run: the row can only be selected.
    Select,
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
    /// The heading of a group under `group_rule`, which goes between cards.
    rule: bool,
    record: Option<RowRef>,
    icons: Vec<BuiltIcon>,
    window: Option<Arc<SectionWindow>>,
    card: Option<BuiltCard>,
}

#[derive(Clone, Debug)]
struct BuiltCard {
    icon: String,
    lines: [Line; 2],
}

impl BuiltCard {
    const ICON: Rect = Rect::new(1, 0, 4, 2);
    /// Where the lines start, with or without an image; one column stays free at their right.
    const TEXT: u16 = 7;
    /// Between the title and what is at its right, at least.
    const GAP: usize = 2;
    /// A narrower panel keeps its rows.
    const MIN_WIDTH: u16 = 28;
    const HEIGHT: u16 = 2;
}

/// Where the cards go, all of them shown.
#[derive(Clone, Copy)]
struct CardLayout {
    /// The empty lines above the first one.
    top: u16,
    /// The empty lines from one to the next.
    gap: u16,
}

impl Row {
    fn plain(line: Line) -> Row {
        Row {
            line,
            bound: None,
            keyed: false,
            heading: false,
            rule: false,
            record: None,
            icons: Vec::new(),
            window: None,
            card: None,
        }
    }

    fn heading(line: Line) -> Row {
        Row {
            heading: true,
            ..Row::plain(line)
        }
    }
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
    title_parts: Vec<TitlePart>,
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
    /// The width that shows the rows whole, 0 when unknown.
    need: u16,
    rows: Vec<Row>,
    footer: Option<Line>,
    buttons: Vec<BuiltButton>,
    /// Rows the button bar reserves at this width, its margins included.
    button_height: u16,
    narrow: bool,
    look: Look,
    flush: bool,
    lift: bool,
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
        let floor = u16::from(self.buttons.is_empty() && !self.empty.is_empty());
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
    pub newer_install: Option<String>,
    pub confirm: Option<Confirm>,
    /// The toast text and the time (ms) it disappears at.
    pub toast: Option<(String, u64)>,
    pub help: bool,
    /// The button design in use (`ui.button_style`, `ui.icons`).
    pub look: Look,
    compact_all: bool,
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
    /// The `id` of each of them, in a small view.
    row_ids: Vec<Option<Value>>,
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
    bar_buttons: Vec<(Rect, BuiltButton)>,
    lists: Vec<(Rect, String)>,
    choices: [Rect; 2],
    dropdown: Option<Dropdown>,
    menus: Vec<(String, Dropdown)>,
    /// Expression texts parsed once: layout rules, filters, `when` and `enabled`.
    exprs: RefCell<HashMap<String, Option<Arc<Expr>>>>,
    filters_off: HashSet<String>,
    pub images: Option<Images>,
    /// The PNG of each card icon, by name.
    tiles: HashMap<String, Vec<u8>>,
}

impl Dashboard {
    pub fn new(def: Definition, view: &str, project: &str) -> Dashboard {
        let in_rows = def.views.get(view).is_some_and(|view| view.small);
        Dashboard {
            def,
            view: view.to_owned(),
            solo: None,
            project: project.to_owned(),
            data: HashMap::new(),
            badge: None,
            newer_install: None,
            confirm: None,
            toast: None,
            help: false,
            look: Look::default(),
            compact_all: false,
            warning: None,
            hover: None,
            pressed: None,
            pointing: false,
            focus: None,
            focusable: Vec::new(),
            in_rows,
            row_focus: in_rows.then_some(0),
            last_click: None,
            selectable: Vec::new(),
            row_ids: Vec::new(),
            scroll: HashMap::new(),
            wheel_focus: None,
            filter: String::new(),
            typing: false,
            pending: None,
            inert: Vec::new(),
            bindings: HashMap::new(),
            hits: Vec::new(),
            bar_buttons: Vec::new(),
            lists: Vec::new(),
            choices: [Rect::default(); 2],
            dropdown: None,
            menus: Vec::new(),
            exprs: RefCell::default(),
            filters_off: HashSet::new(),
            images: None,
            tiles: HashMap::new(),
        }
    }

    /// Whether the view draws icons that [`Dashboard::set_tiles`] would give an image.
    pub fn wants_tiles(&self) -> bool {
        self.images.is_some() && self.card().is_some()
    }

    pub fn set_tiles(&mut self, tiles: HashMap<String, Vec<u8>>) {
        self.tiles = tiles;
    }

    fn card(&self) -> Option<&Card> {
        self.def.views.get(&self.view)?.card.as_ref()
    }

    fn get_look(&self) -> Look {
        Look {
            images: self.look.images && self.images.is_some(),
            compact: if self.compact_all {
                Compact::Always
            } else {
                self.look.compact
            },
            ..self.look
        }
    }

    fn settle_bars<T>(
        &mut self,
        lay_out: impl Fn(&Dashboard) -> Vec<T>,
        get_built: impl Fn(&T) -> &Built,
    ) -> Vec<T> {
        let laid = lay_out(self);
        let compact = self.look.compact == Compact::Auto
            && laid
                .iter()
                .any(|item| get_built(item).look.compact == Compact::Always);
        if !compact {
            return laid;
        }
        self.compact_all = true;
        let settled = lay_out(self);
        self.compact_all = false;
        settled
    }

    pub fn get_bar_buttons(&self) -> impl Iterator<Item = (Rect, Face<'_>)> {
        self.bar_buttons
            .iter()
            .map(|(rect, built)| (*rect, built.face()))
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

    pub fn measure_pane(&mut self, width: u16, now: u64) -> Option<StackPane> {
        let root = self.solo.clone()?;
        let mut panels = Vec::new();
        Definitions::panel_ids(&root, &mut panels);
        let built: Vec<Built> = self.settle_bars(
            |dash| {
                panels
                    .iter()
                    .filter_map(|id| dash.build(id, width, now))
                    .filter(|built| !built.hidden)
                    .collect()
            },
            |built| built,
        );
        let first = built.first()?;
        let label = match panels.as_slice() {
            [id] if first.title_text.is_empty() => id.clone(),
            [_] => first.title_text.clone(),
            _ => "Overview".to_owned(),
        };
        let bounded = match &root {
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

    fn is_small(&self) -> bool {
        self.def.views.get(&self.view).is_some_and(|v| v.small)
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
}

pub(crate) fn covers(area: Rect, at: Option<(u16, u16)>) -> bool {
    at.is_some_and(|point| area.contains(point.into()))
}

type Shown<'r> = (Cow<'r, Row>, &'r [Row]);

type TitlePart = (String, Option<Style>, Option<Bound>, Option<TitleButton>);

#[derive(Clone, Debug)]
struct TitleButton {
    kind: ButtonKind,
    label: String,
    key: String,
}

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
    let all = HashMap::new();
    let vars = PanelVars {
        all: &all,
        panel: None,
        row: None,
        project: "",
        now: 0,
        width: 0,
        hidden,
        filter: "",
        keys: "",
    };
    Template::render(template, &vars)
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

fn to_title_line(parts: &[TitlePart], default: Style) -> Line {
    Line {
        spans: parts
            .iter()
            .map(|(text, style, bound, kind)| {
                let underline = if bound.is_some() && kind.is_none() {
                    Modifier::UNDERLINED
                } else {
                    Modifier::empty()
                };
                (
                    text.clone(),
                    style.unwrap_or(default).add_modifier(underline),
                )
            })
            .collect(),
    }
}

fn get_title_areas<'p>(
    parts: &'p [TitlePart],
    line: &Line,
    x: u16,
    y: u16,
    columns: u16,
) -> impl Iterator<Item = (Rect, &'p TitlePart)> {
    line.spans
        .iter()
        .zip(parts)
        .scan(0u16, |end, ((text, _), part)| {
            let start = *end;
            *end = end.saturating_add(u16::try_from(text::width(text)).unwrap_or(u16::MAX));
            Some((start, *end, part))
        })
        .filter_map(move |(start, end, part)| {
            let area = match &part.3 {
                Some(chip) if chip.label.is_empty() => (end <= columns
                    && end.saturating_sub(start) > button::ICON_WIDTH)
                    .then(|| Rect::new(x.saturating_add(start + 1), y, button::ICON_WIDTH, 1)),
                Some(_) => (end <= columns && end.saturating_sub(start) > 1).then(|| {
                    Rect::new(
                        x.saturating_add(start + 1),
                        y,
                        end.saturating_sub(start) - 1,
                        1,
                    )
                }),
                None => Some(Rect::new(
                    x.saturating_add(start),
                    y,
                    end.min(columns).saturating_sub(start),
                    1,
                ))
                .filter(|area| area.width > 0),
            };
            area.map(|area| (area, part))
        })
}

fn get_title_hits(parts: &[TitlePart], line: &Line, x: u16, y: u16, columns: u16) -> Vec<Hit> {
    get_title_areas(parts, line, x, y, columns)
        .filter_map(|(area, (_, _, bound, _))| {
            bound.as_ref().map(|bound| Hit {
                area,
                bound: bound.clone(),
                row: None,
            })
        })
        .collect()
}

fn get_title_chips<'p>(
    parts: &'p [TitlePart],
    line: &Line,
    x: u16,
    y: u16,
    columns: u16,
) -> Vec<(Rect, &'p TitleButton)> {
    get_title_areas(parts, line, x, y, columns)
        .filter_map(|(area, (_, _, _, chip))| chip.as_ref().map(|chip| (area, chip)))
        .collect()
}

fn unindexed<'r>(records: &[(usize, &'r Record)]) -> Vec<&'r Record> {
    records.iter().map(|(_, row)| *row).collect()
}

/// Every template of a panel, for the sources they name.
fn panel_texts(panel: &Panel) -> Vec<&str> {
    let mut texts: Vec<&str> = panel
        .title
        .parts()
        .into_iter()
        .map(|(text, _)| text)
        .chain([panel.empty.as_str()])
        .collect();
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

#[cfg(test)]
mod tests;
