//! The dashboard definition (§18.2, §18.3): TOML layers merged by id, validated with errors that
//! name the file and line, and compiled once for rendering. A definition is data only: no
//! recompilation is ever needed to change what the dashboard shows (P11).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use rexomp_domain::expr::Expr;
use serde::Deserialize;
use toml::{Table, Value};

use crate::format::{Format, Template};
use crate::theme::Theme;

/// The embedded default: eclips' dashboard and the Work pane (§18.5).
pub const DEFAULT: &str = include_str!("default.toml");

/// Built-in sources (§18.4), computed by the host from rexomp's state.
pub const BUILTINS: [&str; 24] = [
    "rexomp_tabs.active",
    "rexomp_tabs.worktrees",
    "rexomp_tabs.done_week",
    "prs",
    "memory.index",
    "memory.open_questions",
    "memory.recent",
    "inbox.pending",
    "core.health",
    "system.stats",
    "master",
    "masters",
    "sync_main",
    "setup.new",
    "rexomp_tab.task",
    "agent.todo",
    "git.status",
    "git.commits",
    "rexomp_tab.pr",
    "rexomp_tab.tasks",
    "rexomp_tab.upstream",
    "rexomp_tab.screenshots",
    "rexomp_tab.children",
    "triggers",
];

pub const WIDGETS: [&str; 10] = [
    "table",
    "list",
    "kv",
    "meter",
    "sparkline",
    "text",
    "log",
    "badges",
    "buttons",
    "sections",
];

pub const ACTIONS: [&str; 15] = [
    "refresh",
    "jump",
    "open_url",
    "run",
    "send_to_master",
    "send_to_agent",
    "copy",
    "edit_dashboard",
    "open_editor",
    "quit",
    "plugin",
    "dropdown",
    "toggle_filter",
    "start_filter",
    "none",
];

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    #[serde(default)]
    pub views: BTreeMap<String, View>,
    #[serde(default)]
    pub panels: BTreeMap<String, Panel>,
    #[serde(default)]
    pub sources: BTreeMap<String, CommandSource>,
    /// Named styles the renderer uses: `selected` (the focused row), `selected_inactive`.
    #[serde(default)]
    pub styles: BTreeMap<String, String>,
}

impl Definition {
    /// The plugin a source belongs to, for `plugin:<plugin>/<source>`.
    pub fn plugin_of(source: &str) -> Option<&str> {
        source
            .strip_prefix("plugin:")?
            .split_once('/')
            .map(|(p, _)| p)
    }

    /// Drops the panels of plugins that are not enabled, and every mention of them in layouts,
    /// panes and sections: a disabled plugin's panels disappear (§16.7).
    pub fn retain_plugins(&mut self, enabled: &[String]) {
        let off =
            |source: &str| Self::plugin_of(source).is_some_and(|p| !enabled.iter().any(|e| e == p));
        let gone: std::collections::BTreeSet<String> = self
            .panels
            .iter()
            .filter(|(_, panel)| {
                panel.source.as_deref().is_some_and(off)
                    || panel.button_items.as_ref().is_some_and(|b| off(&b.source))
            })
            .map(|(id, _)| id.clone())
            .collect();
        if gone.is_empty() {
            return;
        }
        self.panels.retain(|id, _| !gone.contains(id));
        for panel in self.panels.values_mut() {
            panel.sections.retain(|id| !gone.contains(id));
        }
        for view in self.views.values_mut() {
            for layout in &mut view.layouts {
                if let Some(root) = layout.root.without(&gone) {
                    layout.root = root;
                }
            }
            view.panes = view
                .panes
                .iter()
                .map(|pane| {
                    pane.panels()
                        .iter()
                        .filter(|id| !gone.contains(*id))
                        .cloned()
                        .collect::<Vec<_>>()
                })
                .filter(|ids| !ids.is_empty())
                .map(PaneGroup::Stack)
                .collect();
        }
    }
}

impl Node {
    /// This node without the `gone` panels; `None` when nothing is left.
    fn without(&self, gone: &std::collections::BTreeSet<String>) -> Option<Node> {
        match self {
            Node::Panel(id) => (!gone.contains(id)).then(|| self.clone()),
            Node::Row { row, size } => {
                let row: Vec<Node> = row.iter().filter_map(|n| n.without(gone)).collect();
                (!row.is_empty()).then(|| Node::Row {
                    row,
                    size: size.clone(),
                })
            }
            Node::Col { col, size } => {
                let col: Vec<Node> = col.iter().filter_map(|n| n.without(gone)).collect();
                (!col.is_empty()).then(|| Node::Col {
                    col,
                    size: size.clone(),
                })
            }
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct View {
    #[serde(default)]
    pub header: Header,
    /// The last line: key hints; `{keys}` is what the focused zone's keys do.
    #[serde(default)]
    pub footer: Option<Segments>,
    /// Keys of the whole view (`q = { action = "quit" }`).
    #[serde(default)]
    pub keys: BTreeMap<String, ActionSpec>,
    /// `rounded` draws btop-style boxes (titles in the top border, footers in the bottom one);
    /// otherwise a title rule.
    #[serde(default)]
    pub frame: Option<String>,
    #[serde(default)]
    pub layouts: Vec<LayoutRule>,
    #[serde(default)]
    pub panes: Vec<PaneGroup>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum PaneGroup {
    Panel(String),
    Stack(Vec<String>),
}

impl PaneGroup {
    pub fn panels(&self) -> &[String] {
        match self {
            PaneGroup::Panel(id) => std::slice::from_ref(id),
            PaneGroup::Stack(ids) => ids,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Header {
    #[serde(default)]
    pub left: Segments,
    #[serde(default)]
    pub right: Segments,
}

/// A line of text: one template, or styled parts (`[{ text = "{branch}", style = "bold green" }]`).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Segments {
    Text(String),
    Parts(Vec<Segment>),
}

impl Default for Segments {
    fn default() -> Segments {
        Segments::Text(String::new())
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub text: String,
    #[serde(default)]
    pub style: Option<StyleRule>,
}

impl Segments {
    /// Each part's template and style.
    pub fn parts(&self) -> Vec<(&str, Option<&StyleRule>)> {
        match self {
            Segments::Text(text) => vec![(text.as_str(), None)],
            Segments::Parts(parts) => parts
                .iter()
                .map(|p| (p.text.as_str(), p.style.as_ref()))
                .collect(),
        }
    }
}

/// An expression may hold templates (`"{source:git.commits/meta.behind|0} > 0"`), filled
/// before it is parsed; this checks both.
pub fn check_expr(text: &str) -> Result<(), String> {
    Template::check(text)?;
    let mut plain = String::new();
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '{' => {
                if depth == 0 {
                    plain.push('0');
                }
                depth += 1;
            }
            '}' => depth = depth.saturating_sub(1),
            c if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    Expr::parse(&plain).map(drop).map_err(|e| e.to_string())
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LayoutRule {
    pub when: String,
    pub root: Node,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Node {
    Panel(String),
    Row {
        row: Vec<Node>,
        #[serde(default)]
        size: Option<Size>,
    },
    Col {
        col: Vec<Node>,
        #[serde(default)]
        size: Option<Size>,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Size {
    Columns(u16),
    Fill(String),
    Pct {
        pct: u16,
        #[serde(default)]
        min: Option<u16>,
        #[serde(default)]
        max: Option<u16>,
        /// An expression over `width` and `need` (the other columns' content width) capping it.
        #[serde(default)]
        fit: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    #[serde(default)]
    pub title: String,
    pub widget: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub params: Table,
    #[serde(default)]
    pub filter: Option<String>,
    #[serde(default)]
    pub sort: Vec<SortKey>,
    #[serde(default)]
    pub height: Height,
    #[serde(default)]
    pub number_rows: bool,
    #[serde(default = "Panel::none")]
    pub empty: String,
    #[serde(default)]
    pub hide_when: Option<String>,
    #[serde(default = "Panel::overflow")]
    pub overflow: String,
    #[serde(default)]
    pub header: Option<String>,
    #[serde(default)]
    pub footer: Option<String>,
    /// `rounded`, `rule` or `none` (no title, no border), else the view's frame.
    #[serde(default)]
    pub frame: Option<String>,
    /// The frame's style (`cyan`).
    #[serde(default)]
    pub border: Option<String>,
    /// The title's style in a frame (`bold cyan`).
    #[serde(default)]
    pub title_style: Option<String>,
    /// A Nerd Font icon before the title, unless `ui.icons = false`.
    #[serde(default)]
    pub icon: Option<String>,
    /// `sections`: the panels drawn one after the other inside this one, each under its title.
    #[serde(default)]
    pub sections: Vec<String>,
    /// `/` types a filter over the rows; `{filter}` in templates.
    #[serde(default)]
    pub filterable: bool,
    /// Rows where this expression holds skip the `/` filter and a section's row cap.
    #[serde(default)]
    pub keep: Option<String>,
    /// `buttons`: one more button per row of a source.
    #[serde(default)]
    pub button_items: Option<ButtonItems>,
    /// Key hints, shown before the footer when the panel is the last of its column.
    #[serde(default)]
    pub hint: Option<String>,
    /// `table`: a dim underlined row of column labels.
    #[serde(default)]
    pub header_row: bool,
    #[serde(default)]
    pub columns: Vec<Column>,
    /// `list`: one template per item.
    #[serde(default)]
    pub line: Option<String>,
    /// `list`, `badges`, `kv`: style of each item.
    #[serde(default)]
    pub style: Option<StyleRule>,
    #[serde(default)]
    pub keys: BTreeMap<String, ActionSpec>,
    #[serde(default, deserialize_with = "deserialize_row_actions")]
    pub row_action: Vec<ActionSpec>,
    #[serde(default)]
    pub row_icons: Vec<RowIcon>,
    /// `digits` (1–9, numbered across panels), a letter (`d`: d1–d9) or `none`.
    #[serde(default)]
    pub row_keys: Option<String>,
    /// Rows grouped under headings by this field, in `groups` order; empty groups are hidden.
    #[serde(default)]
    pub group_by: Option<String>,
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(default)]
    pub buttons: Vec<Button>,
    /// `sparkline`: the numeric field. `meter` always reads `pct`.
    #[serde(default)]
    pub field: Option<String>,
    /// `log`: lines kept; `sparkline`: points.
    #[serde(default)]
    pub window: Option<u16>,
    /// `log`: a substring shown in the warn style.
    #[serde(default)]
    pub highlight: Option<String>,
    #[serde(default)]
    pub remove: bool,
}

impl Panel {
    fn none() -> String {
        "none".to_owned()
    }

    fn overflow() -> String {
        "… {hidden} more".to_owned()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SortKey {
    pub field: String,
    #[serde(default)]
    pub order: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Height {
    #[serde(default = "Height::one")]
    pub min: u16,
    /// A number of lines, or `rows` / `rows+N` (the content, plus N).
    #[serde(default)]
    pub max: Option<Value>,
    #[serde(default = "Height::one_i")]
    pub priority: i64,
    /// Takes the room left in its column, whatever its content.
    #[serde(default)]
    pub fill: bool,
}

impl Default for Height {
    fn default() -> Height {
        Height {
            min: 1,
            max: None,
            priority: 1,
            fill: false,
        }
    }
}

impl Height {
    fn one() -> u16 {
        1
    }

    fn one_i() -> i64 {
        1
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub field: String,
    /// The header row's label; the field name by default.
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub style: Option<StyleRule>,
    #[serde(default)]
    pub flex: Option<u16>,
    /// Columns, or `content` (the longest value).
    #[serde(default)]
    pub max: Option<Value>,
    #[serde(default)]
    pub min: Option<u16>,
    #[serde(default)]
    pub width: Option<u16>,
    /// Other columns are dropped (lowest `drop` first) before this one falls under it.
    #[serde(default)]
    pub protect: Option<u16>,
    #[serde(default)]
    pub drop: Option<u16>,
    #[serde(default)]
    pub hide_below: Option<u16>,
    #[serde(default)]
    pub align: Option<String>,
    /// Value → glyph, for `format = "icon"`.
    #[serde(default)]
    pub icons: BTreeMap<String, String>,
    #[serde(default)]
    pub parts: Vec<Segment>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum StyleRule {
    Token(String),
    By {
        by: String,
        map: BTreeMap<String, String>,
        #[serde(default)]
        default: Option<String>,
    },
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ActionSpec {
    pub action: String,
    /// Templated: a rexompTab for `jump`, a URL for `open_url`, a block for `send_to_agent`.
    #[serde(default)]
    pub target: Option<String>,
    /// Templated text for `send_to_master`, `send_to_agent`, `copy`.
    #[serde(default)]
    pub text: Option<String>,
    /// `run`: argv, each item templated; no shell unless you write `sh -c`.
    #[serde(default)]
    pub command: Vec<String>,
    /// `run`: in a service pane instead of a toast.
    #[serde(default)]
    pub pane: bool,
    /// Asks first, with this templated question (`true` asks "Run it?").
    #[serde(default)]
    pub confirm: Option<Value>,
    /// Shown only when this expression holds (buttons).
    #[serde(default)]
    pub when: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Button {
    pub key: String,
    pub label: String,
    pub action: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub pane: bool,
    #[serde(default)]
    pub confirm: Option<Value>,
    #[serde(default)]
    pub when: Option<String>,
    /// Its color and icon (`editor`, `pr`, `remove`, …); `action` by default.
    #[serde(default)]
    pub kind: Option<String>,
    /// Drawn but inactive while this expression does not hold.
    #[serde(default)]
    pub enabled: Option<String>,
    #[serde(default)]
    pub row: bool,
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RowIcon {
    pub key: String,
    #[serde(default)]
    pub kind: Option<String>,
    pub action: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub pane: bool,
    #[serde(default)]
    pub confirm: Option<Value>,
    #[serde(default)]
    pub when: Option<String>,
}

impl RowIcon {
    pub fn spec(&self) -> ActionSpec {
        ActionSpec {
            action: self.action.clone(),
            target: self.target.clone(),
            text: self.text.clone(),
            command: self.command.clone(),
            pane: self.pane,
            confirm: self.confirm.clone(),
            when: self.when.clone(),
        }
    }
}

/// Buttons made from a source's rows: every field is a template over the row.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ButtonItems {
    pub source: String,
    #[serde(default)]
    pub filter: Option<String>,
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub kind: Option<String>,
    pub action: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub pane: bool,
    #[serde(default)]
    pub confirm: Option<Value>,
}

impl ButtonItems {
    pub fn spec(&self) -> ActionSpec {
        ActionSpec {
            action: self.action.clone(),
            target: self.target.clone(),
            text: self.text.clone(),
            command: self.command.clone(),
            pane: self.pane,
            confirm: self.confirm.clone(),
            when: None,
        }
    }
}

impl Button {
    pub fn spec(&self) -> ActionSpec {
        ActionSpec {
            action: self.action.clone(),
            target: self.target.clone(),
            text: self.text.clone(),
            command: self.command.clone(),
            pane: self.pane,
            confirm: self.confirm.clone(),
            when: self.when.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CommandSource {
    pub command: Vec<String>,
    /// `root` (the main checkout), `worktree` (a rexompTab's) or `config`.
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub every: Option<String>,
    #[serde(default)]
    pub on: Vec<String>,
    #[serde(default)]
    pub timeout: Option<String>,
    #[serde(default)]
    pub env: Vec<String>,
    #[serde(default)]
    pub shape: Option<String>,
    #[serde(default)]
    pub remove: bool,
}

/// One problem, located when possible.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefError {
    pub file: Option<PathBuf>,
    pub line: Option<usize>,
    pub message: String,
}

impl fmt::Display for DefError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.file, self.line) {
            (Some(file), Some(line)) => write!(
                f,
                "{}:{line}: {}",
                file.file_name().map_or_else(
                    || file.display().to_string(),
                    |n| n.to_string_lossy().into_owned()
                ),
                self.message
            ),
            (Some(file), None) => write!(f, "{}: {}", file.display(), self.message),
            _ => write!(f, "{}", self.message),
        }
    }
}

/// One file of the merge, in order (§18.2).
#[derive(Clone, Debug)]
pub struct LayerText {
    pub file: Option<PathBuf>,
    pub text: String,
}

pub struct Definitions;

impl Definitions {
    /// The default, then each layer that exists; a missing file is no layer, an unreadable one
    /// is an error.
    pub fn layers(files: &[PathBuf]) -> Result<Vec<LayerText>, Vec<DefError>> {
        let mut layers = vec![LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        }];
        let mut errors = Vec::new();
        for file in files {
            match std::fs::read_to_string(file) {
                Ok(text) => layers.push(LayerText {
                    file: Some(file.clone()),
                    text,
                }),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => errors.push(DefError {
                    file: Some(file.clone()),
                    line: None,
                    message: format!("cannot read: {error}"),
                }),
            }
        }
        if errors.is_empty() {
            Ok(layers)
        } else {
            Err(errors)
        }
    }

    /// Merges and validates; every problem is reported, none is applied.
    pub fn load(layers: &[LayerText]) -> Result<Definition, Vec<DefError>> {
        let mut merged = Table::new();
        let mut errors = Vec::new();
        let mut parsed = Vec::new();
        for layer in layers {
            let upgraded = layer
                .file
                .as_ref()
                .and_then(|_| crate::migrate::upgrade(&layer.text));
            match upgraded.as_deref().unwrap_or(&layer.text).parse::<Table>() {
                Ok(table) => parsed.push((layer, table)),
                Err(error) => errors.push(DefError {
                    file: layer.file.clone(),
                    line: error.span().map(|span| line_of(&layer.text, span.start)),
                    message: format!("invalid TOML: {}", error.message().trim()),
                }),
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        for (layer, table) in &parsed {
            errors.extend(
                Self::find_inherited_clashes(&merged, table)
                    .into_iter()
                    .map(|(id, key)| DefError {
                        file: layer.file.clone(),
                        line: find_line(
                            &layer.text,
                            "panels",
                            &id,
                            Some(&format!("key = \"{key}\"")),
                        ),
                        message: format!(
                            "panels.{id}: key \"{key}\" is already used by an inherited button"
                        ),
                    }),
            );
            Self::merge(&mut merged, table.clone());
        }
        // Where each entry was last set, to locate errors.
        let locate =
            |section: &str, id: &str, needle: Option<&str>| -> (Option<PathBuf>, Option<usize>) {
                for (layer, table) in parsed.iter().rev() {
                    if table
                        .get(section)
                        .and_then(Value::as_table)
                        .is_some_and(|t| t.contains_key(id))
                    {
                        return (
                            layer.file.clone(),
                            find_line(&layer.text, section, id, needle),
                        );
                    }
                }
                (None, None)
            };
        let mut error = |section: &str, id: &str, needle: Option<&str>, message: String| {
            let (file, line) = locate(section, id, needle);
            errors.push(DefError {
                file,
                line,
                message,
            });
        };
        let mut panels = BTreeMap::new();
        for (id, value) in merged
            .get("panels")
            .and_then(Value::as_table)
            .cloned()
            .unwrap_or_default()
        {
            match Panel::deserialize(value) {
                Ok(panel) => {
                    panels.insert(id, panel);
                }
                Err(e) => {
                    let message = e.to_string();
                    let needle = message.split('`').nth(1).map(str::to_owned);
                    error(
                        "panels",
                        &id,
                        needle.as_deref(),
                        format!("panels.{id}: {}", first_line(&message)),
                    );
                }
            }
        }
        let mut sources = BTreeMap::new();
        for (id, value) in merged
            .get("sources")
            .and_then(Value::as_table)
            .cloned()
            .unwrap_or_default()
        {
            match CommandSource::deserialize(value) {
                Ok(source) => {
                    sources.insert(id, source);
                }
                Err(e) => {
                    let message = e.to_string();
                    error(
                        "sources",
                        &id,
                        None,
                        format!("sources.{id}: {}", first_line(&message)),
                    );
                }
            }
        }
        let mut views = BTreeMap::new();
        for (id, value) in merged
            .get("views")
            .and_then(Value::as_table)
            .cloned()
            .unwrap_or_default()
        {
            match View::deserialize(value) {
                Ok(view) => {
                    views.insert(id, view);
                }
                Err(e) => error(
                    "views",
                    &id,
                    None,
                    format!("views.{id}: {}", first_line(&e.to_string())),
                ),
            }
        }
        let mut styles = BTreeMap::new();
        for (name, value) in merged
            .get("styles")
            .and_then(Value::as_table)
            .cloned()
            .unwrap_or_default()
        {
            match value.as_str() {
                Some(style) => {
                    styles.insert(name, style.to_owned());
                }
                None => error(
                    "styles",
                    &name,
                    None,
                    format!("styles.{name}: expected a style string like \"bold bg:#282c38\""),
                ),
            }
        }
        for key in merged.keys().filter(|k| {
            !["v", "views", "panels", "sources", "styles", "templates"].contains(&k.as_str())
        }) {
            error(
                "",
                "",
                Some(key),
                format!(
                    "unknown key `{key}` (expected v, views, panels, sources, styles, templates)"
                ),
            );
        }
        let definition = Definition {
            views,
            panels,
            sources,
            styles,
        };
        for (section, id, needle, message) in Self::check(&definition) {
            error(section, &id, needle.as_deref(), message);
        }
        if errors.is_empty() {
            Ok(definition)
        } else {
            Err(errors)
        }
    }

    /// Tables merge by key; `remove = true` deletes a panel or source; `layouts` replace whole,
    /// and so drop the `panes` below them unless they come with their own.
    fn merge(base: &mut Table, over: Table) {
        for (key, value) in over {
            match (base.get_mut(&key), value) {
                (Some(Value::Table(base_table)), Value::Table(over_table)) => {
                    if over_table.get("remove").and_then(Value::as_bool) == Some(true) {
                        base.remove(&key);
                        continue;
                    }
                    if over_table.contains_key("layouts") && !over_table.contains_key("panes") {
                        base_table.remove("panes");
                    }
                    Self::merge(base_table, over_table);
                }
                (_, Value::Table(over_table))
                    if over_table.get("remove").and_then(Value::as_bool) == Some(true) =>
                {
                    base.remove(&key);
                }
                (_, Value::Table(over_table)) => {
                    let mut fresh = Table::new();
                    Self::merge(&mut fresh, over_table);
                    base.insert(key, Value::Table(fresh));
                }
                (below, Value::Array(items)) if items.iter().any(is_inherited_marker) => {
                    let inherited = below
                        .and_then(Value::as_array_mut)
                        .map(std::mem::take)
                        .unwrap_or_default();
                    let expanded = items
                        .into_iter()
                        .flat_map(|item| {
                            if is_inherited_marker(&item) {
                                inherited.clone()
                            } else {
                                vec![item]
                            }
                        })
                        .collect();
                    base.insert(key, Value::Array(expanded));
                }
                (_, value) => {
                    base.insert(key, value);
                }
            }
        }
    }

    fn find_inherited_clashes(base: &Table, over: &Table) -> Vec<(String, String)> {
        over.get("panels")
            .and_then(Value::as_table)
            .into_iter()
            .flatten()
            .filter_map(|(id, panel)| Some((id, panel.get("buttons")?.as_array()?)))
            .filter(|(_, buttons)| buttons.iter().any(is_inherited_marker))
            .flat_map(|(id, buttons)| {
                let inherited: Vec<&str> = base
                    .get("panels")
                    .and_then(|panels| panels.get(id))
                    .and_then(|panel| panel.get("buttons"))
                    .and_then(Value::as_array)
                    .map(|buttons| list_button_keys(buttons).collect())
                    .unwrap_or_default();
                list_button_keys(buttons)
                    .filter(|key| inherited.contains(key))
                    .map(|key| (id.clone(), key.to_owned()))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Semantic checks: widgets, sources, expressions, templates, formats, styles, actions,
    /// and layouts and panes naming panels that exist.
    fn check(def: &Definition) -> Vec<(&'static str, String, Option<String>, String)> {
        let mut out = Vec::new();
        for (name, style) in &def.styles {
            if let Err(token) = crate::theme::Theme::style(style) {
                out.push((
                    "styles",
                    name.clone(),
                    None,
                    format!("styles.{name}: unknown style \"{token}\""),
                ));
            }
        }
        for (id, panel) in &def.panels {
            let mut bad = |needle: &str, message: String| {
                out.push((
                    "panels",
                    id.clone(),
                    Some(needle.to_owned()),
                    format!("panels.{id}: {message}"),
                ));
            };
            if !WIDGETS.contains(&panel.widget.as_str()) {
                bad(
                    &panel.widget,
                    format!(
                        "unknown widget \"{}\" (one of {})",
                        panel.widget,
                        WIDGETS.join(", ")
                    ),
                );
            }
            match panel.source.as_deref() {
                None if !["buttons", "text", "sections"].contains(&panel.widget.as_str()) => {
                    bad("widget", "needs a source".to_owned());
                }
                Some(source) => {
                    if let Err(message) = Self::source_ok(def, source) {
                        bad(source, message);
                    }
                }
                None => {}
            }
            for section in &panel.sections {
                if !def.panels.contains_key(section) {
                    bad(section, format!("section \"{section}\" is not a panel"));
                }
            }
            if let Some(frame) = &panel.frame
                && !["rounded", "rule", "none"].contains(&frame.as_str())
            {
                bad(
                    frame,
                    format!("unknown frame \"{frame}\" (rounded, rule or none)"),
                );
            }
            for style in panel.border.iter().chain(panel.title_style.iter()) {
                if let Err(token) = crate::theme::Theme::style(style) {
                    bad(style, format!("unknown style \"{token}\""));
                }
            }
            if let Some(items) = &panel.button_items {
                if let Err(message) = Self::source_ok(def, &items.source) {
                    bad(&items.source, message);
                }
                for text in [&items.key, &items.label]
                    .into_iter()
                    .chain(items.kind.iter())
                {
                    if let Err(e) = Template::check(text) {
                        bad(text, e);
                    }
                }
                if let Some(filter) = &items.filter
                    && let Err(e) = check_expr(filter)
                {
                    bad(filter, format!("filter: {e}"));
                }
                if let Err(message) = Self::action_ok(def, &items.spec()) {
                    bad(&items.action, message);
                }
            }
            for (name, text) in [("filter", &panel.filter), ("keep", &panel.keep)] {
                if let Some(text) = text
                    && let Err(e) = Expr::parse(text)
                {
                    bad(name, format!("{name}: {e}"));
                }
            }
            if let Some(hide) = &panel.hide_when
                && !["empty", "source_missing", "never"].contains(&hide.as_str())
                && let Err(e) = Expr::parse(hide)
            {
                bad("hide_when", format!("hide_when: {e}"));
            }
            for (name, text) in [
                ("title", Some(&panel.title)),
                ("header", panel.header.as_ref()),
                ("footer", panel.footer.as_ref()),
                ("hint", panel.hint.as_ref()),
                ("line", panel.line.as_ref()),
                ("overflow", Some(&panel.overflow)),
            ] {
                if let Some(text) = text
                    && let Err(e) = Template::check(text)
                {
                    bad(name, format!("{name}: {e}"));
                }
            }
            for column in &panel.columns {
                if let Some(format) = &column.format
                    && !Format::known(format)
                {
                    bad(
                        format,
                        format!("column {}: unknown format \"{format}\"", column.field),
                    );
                }
                if let Some(align) = &column.align
                    && align != "left"
                    && align != "right"
                {
                    bad(
                        align,
                        format!("column {}: align is left or right", column.field),
                    );
                }
                if let Some(Value::String(max)) = &column.max
                    && max != "content"
                {
                    bad(
                        max,
                        format!("column {}: max is a number or \"content\"", column.field),
                    );
                }
                if let Some(message) = Self::style_ok(column.style.as_ref()) {
                    bad("style", format!("column {}: {message}", column.field));
                }
                if let Some((text, message)) = column.parts.iter().find_map(|part| {
                    Template::check(&part.text)
                        .err()
                        .or_else(|| Self::style_ok(part.style.as_ref()))
                        .map(|message| (part.text.as_str(), message))
                }) {
                    bad(text, format!("column {}: {message}", column.field));
                }
            }
            if let Some(message) = Self::style_ok(panel.style.as_ref()) {
                bad("style", message);
            }
            if let Some(max) = &panel.height.max {
                let ok = match max {
                    Value::Integer(n) => *n >= 0,
                    Value::String(s) => {
                        s == "rows"
                            || s.strip_prefix("rows+")
                                .is_some_and(|n| n.parse::<u16>().is_ok())
                    }
                    _ => false,
                };
                if !ok {
                    bad(
                        "max",
                        "height.max is a number, \"rows\" or \"rows+N\"".to_owned(),
                    );
                }
            }
            if let Some(keys) = &panel.row_keys
                && !["digits", "none"].contains(&keys.as_str())
                && crate::dashboard::Dashboard::key_letter(keys).is_none()
            {
                bad(
                    keys,
                    "row_keys is digits, none or a letter (d: d1-d9)".to_owned(),
                );
            }
            for button in &panel.buttons {
                if let Some(kind) = &button.kind
                    && !kind.contains('{')
                    && crate::theme::Theme::button_kind(kind).is_none()
                {
                    let known: Vec<&str> =
                        crate::theme::BUTTON_KINDS.iter().map(|(n, _)| *n).collect();
                    bad(
                        kind,
                        format!(
                            "unknown button kind \"{kind}\" (one of {})",
                            known.join(", ")
                        ),
                    );
                }
                if let Some(enabled) = &button.enabled
                    && let Err(e) = check_expr(enabled)
                {
                    bad(enabled, format!("enabled: {e}"));
                }
                if let Err(message) = Self::dropdown_ok(button) {
                    bad(&button.action, message);
                }
            }
            for label in panel
                .row_icons
                .iter()
                .filter_map(|icon| icon.label.as_ref())
            {
                if let Err(e) = Template::check(label) {
                    bad(label, e);
                }
            }
            let buttons: Vec<ActionSpec> = panel.buttons.iter().map(Button::spec).collect();
            let icons: Vec<ActionSpec> = panel.row_icons.iter().map(RowIcon::spec).collect();
            let actions = panel
                .keys
                .values()
                .chain(panel.row_action.iter())
                .chain(buttons.iter())
                .chain(icons.iter());
            for action in actions {
                if let Err(message) = Self::action_ok(def, action) {
                    bad(&action.action, message);
                }
            }
        }
        for (id, source) in &def.sources {
            let mut bad = |message: String| {
                out.push((
                    "sources",
                    id.clone(),
                    None,
                    format!("sources.{id}: {message}"),
                ))
            };
            if source.command.is_empty() {
                bad("command is empty".to_owned());
            }
            for (name, value) in [("every", &source.every), ("timeout", &source.timeout)] {
                if let Some(value) = value
                    && rexomp_domain::duration::parse(value).is_none()
                {
                    bad(format!("{name}: {value:?} is not a duration (10s, 2m, 1h)"));
                }
            }
            if let Some(shape) = &source.shape
                && !["records", "meters", "text", "lines"].contains(&shape.as_str())
            {
                bad(format!("shape {shape:?}: records, meters, text or lines"));
            }
            if let Some(cwd) = &source.cwd
                && !["root", "worktree", "config"].contains(&cwd.as_str())
            {
                bad(format!("cwd {cwd:?}: root, worktree or config"));
            }
        }
        for (name, view) in &def.views {
            let footer = view.footer.clone().unwrap_or_default();
            for (text, style) in [&view.header.left, &view.header.right, &footer]
                .into_iter()
                .flat_map(Segments::parts)
            {
                if let Some(message) = match style {
                    Some(StyleRule::By { .. }) => {
                        Some("a header or footer part has no row to style by".to_owned())
                    }
                    rule => Self::style_ok(rule),
                } {
                    out.push((
                        "views",
                        name.clone(),
                        None,
                        format!("views.{name}: {message}"),
                    ));
                }
                if let Err(e) = Template::check(text) {
                    out.push((
                        "views",
                        name.clone(),
                        None,
                        format!("views.{name}.header: {e}"),
                    ));
                }
            }
            for (key, action) in &view.keys {
                if let Err(message) = Self::action_ok(def, action) {
                    out.push((
                        "views",
                        name.clone(),
                        Some(key.clone()),
                        format!("views.{name}.keys.{key}: {message}"),
                    ));
                }
            }
            if let Some(frame) = &view.frame
                && !["rounded", "rule"].contains(&frame.as_str())
            {
                out.push((
                    "views",
                    name.clone(),
                    None,
                    format!("views.{name}: unknown frame \"{frame}\" (rounded or rule)"),
                ));
            }
            for rule in &view.layouts {
                if let Err(e) = Expr::parse(&rule.when) {
                    out.push((
                        "views",
                        name.clone(),
                        Some(rule.when.clone()),
                        format!("views.{name}: when: {e}"),
                    ));
                }
                let mut ids = Vec::new();
                Self::panel_ids(&rule.root, &mut ids);
                for id in ids {
                    if !def.panels.contains_key(&id) {
                        out.push((
                            "views",
                            name.clone(),
                            Some(id.clone()),
                            format!(
                                "views.{name}: layout names panel \"{id}\", which does not exist"
                            ),
                        ));
                    }
                }
                Self::size_ok(&rule.root, name, &mut out);
            }
            view.panes
                .iter()
                .flat_map(PaneGroup::panels)
                .filter(|id| !def.panels.contains_key(*id))
                .for_each(|id| {
                    out.push((
                        "views",
                        name.clone(),
                        Some(id.clone()),
                        format!("views.{name}: panes name panel \"{id}\", which does not exist"),
                    ))
                });
        }
        out
    }

    fn size_ok(
        node: &Node,
        view: &str,
        out: &mut Vec<(&'static str, String, Option<String>, String)>,
    ) {
        if let Node::Row {
            row: children,
            size,
        }
        | Node::Col {
            col: children,
            size,
        } = node
        {
            match size {
                Some(Size::Fill(text)) if text != "fill" => out.push((
                    "views",
                    view.to_owned(),
                    Some(text.clone()),
                    format!("views.{view}: size {text:?}: \"fill\", a number or {{ pct = … }}"),
                )),
                Some(Size::Pct { fit: Some(fit), .. }) => {
                    if let Err(e) = Expr::parse(fit) {
                        out.push((
                            "views",
                            view.to_owned(),
                            Some(fit.clone()),
                            format!("views.{view}: fit: {e}"),
                        ));
                    }
                }
                _ => {}
            }
            for child in children {
                Self::size_ok(child, view, out);
            }
        }
    }

    pub fn panel_ids(node: &Node, out: &mut Vec<String>) {
        match node {
            Node::Panel(id) => out.push(id.clone()),
            Node::Row { row: children, .. } | Node::Col { col: children, .. } => {
                for child in children {
                    Self::panel_ids(child, out);
                }
            }
        }
    }

    fn source_ok(def: &Definition, source: &str) -> Result<(), String> {
        match source.split_once(':') {
            Some(("builtin", id)) if BUILTINS.contains(&id) => Ok(()),
            Some(("builtin", id)) => Err(format!(
                "unknown built-in source \"{id}\" (see `rexomp dashboard sources`)"
            )),
            Some(("command", id)) if def.sources.contains_key(id) => Ok(()),
            Some(("command", id)) => Err(format!("source command:{id} has no [sources.{id}]")),
            Some(("plugin", id))
                if id
                    .split_once('/')
                    .is_some_and(|(p, s)| !p.is_empty() && !s.is_empty()) =>
            {
                Ok(())
            }
            _ => Err(format!(
                "source \"{source}\": builtin:<id>, command:<id> or plugin:<plugin>/<id>"
            )),
        }
    }

    fn style_ok(rule: Option<&StyleRule>) -> Option<String> {
        let tokens: Vec<&String> = match rule? {
            StyleRule::Token(token) => vec![token],
            StyleRule::By { map, default, .. } => map.values().chain(default.iter()).collect(),
        };
        tokens
            .into_iter()
            .find_map(|spec| Theme::style(spec).err())
            .map(|token| {
                format!(
                    "unknown style \"{token}\" (one of {})",
                    Theme::TOKENS.join(", ")
                )
            })
    }

    fn dropdown_ok(button: &Button) -> Result<(), String> {
        match (button.action.as_str(), button.source.as_deref()) {
            ("dropdown", Some("plugin:zed/tasks")) => Ok(()),
            ("dropdown", Some(source)) => Err(format!(
                "dropdown source \"{source}\": only plugin:zed/tasks"
            )),
            ("dropdown", None) => Err("action dropdown needs a source".to_owned()),
            (_, Some(_)) => Err(format!(
                "source is only for action dropdown, not \"{}\"",
                button.action
            )),
            (_, None) => Ok(()),
        }
    }

    fn action_ok(def: &Definition, action: &ActionSpec) -> Result<(), String> {
        let name = action.action.split(':').next().unwrap_or_default();
        if name == "plugin" && !action.action.contains('/') {
            return Err(format!(
                "action \"{}\": plugin:<plugin>/<action>",
                action.action
            ));
        }
        if !ACTIONS.contains(&name) {
            return Err(format!(
                "unknown action \"{}\" (one of {})",
                action.action,
                ACTIONS.join(", ")
            ));
        }
        if name == "run" && action.command.is_empty() {
            return Err("action run needs a command".to_owned());
        }
        if name == "toggle_filter" {
            let target = action.target.as_deref().unwrap_or_default();
            if !def.panels.contains_key(target) {
                return Err(format!("toggle_filter target \"{target}\" is not a panel"));
            }
        }
        for text in action
            .target
            .iter()
            .chain(action.text.iter())
            .chain(action.command.iter())
        {
            Template::check(text)?;
        }
        if let Some(when) = &action.when {
            check_expr(when).map_err(|e| format!("when: {e}"))?;
        }
        Ok(())
    }
}

fn deserialize_row_actions<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<ActionSpec>, D::Error> {
    let value = Value::deserialize(deserializer)?;
    if value.is_array() {
        value.try_into::<Vec<ActionSpec>>()
    } else {
        value.try_into::<ActionSpec>().map(|spec| vec![spec])
    }
    .map_err(serde::de::Error::custom)
}

fn is_inherited_marker(value: &Value) -> bool {
    value.as_str() == Some("...")
}

fn list_button_keys(buttons: &[Value]) -> impl Iterator<Item = &str> {
    buttons
        .iter()
        .filter_map(|button| button.get("key")?.as_str())
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or(text).trim()
}

fn line_of(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].matches('\n').count() + 1
}

/// The line of `[section.id]` (or `section.id` keys), then of `needle` after it when given.
fn find_line(text: &str, section: &str, id: &str, needle: Option<&str>) -> Option<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let header = if section.is_empty() {
        None
    } else {
        lines.iter().position(|line| {
            let line = line.trim();
            line.starts_with('[')
                && (line.contains(&format!("{section}.{id}]"))
                    || line.contains(&format!("{section}.{id}.")))
                || line.starts_with(&format!("{section}.{id}"))
        })
    };
    let start = header.unwrap_or(0);
    if let Some(needle) = needle.filter(|n| !n.is_empty()) {
        let end = lines
            .iter()
            .enumerate()
            .skip(start + 1)
            .find(|(_, line)| {
                line.trim_start().starts_with('[') && !line.trim_start().starts_with("[[")
            })
            .map_or(lines.len(), |(i, _)| i);
        if let Some(i) = (start..end).find(|i| lines[*i].contains(needle)) {
            return Some(i + 1);
        }
    }
    header.map(|i| i + 1)
}

/// `dashboard.toml` and `projects/<project>.toml` under `dir` (§18.2).
pub fn files(dir: &Path, project: &str) -> Vec<PathBuf> {
    vec![
        dir.join("dashboard.toml"),
        dir.join("projects").join(format!("{project}.toml")),
    ]
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{DEFAULT, Definitions, LayerText};

    fn layer(name: &str, text: &str) -> LayerText {
        LayerText {
            file: Some(PathBuf::from(format!("/c/{name}"))),
            text: text.to_owned(),
        }
    }

    fn default() -> LayerText {
        LayerText {
            file: None,
            text: DEFAULT.to_owned(),
        }
    }

    #[test]
    fn the_default_definition_is_valid() {
        let def = Definitions::load(&[default()]).unwrap();
        assert!(def.panels.contains_key("active"));
        assert!(def.views.contains_key("master") && def.views.contains_key("rexomp_tab"));
    }

    #[test]
    fn a_missing_layer_is_skipped_and_an_unreadable_one_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = tmp.path().join("missing.toml");
        assert_eq!(Definitions::layers(&[missing]).unwrap().len(), 1);
        let errors = Definitions::layers(&[tmp.path().to_owned()]).unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0].file.as_deref(), Some(tmp.path()));
    }

    #[test]
    fn a_disabled_plugin_takes_its_panels_out_of_layouts() {
        let mut def = Definitions::load(&[default()]).unwrap();
        def.retain_plugins(&["usage".to_owned()]);
        assert!(!def.panels.contains_key("deploy") && def.panels.contains_key("usage"));
        let mut ids = Vec::new();
        for layout in &def.views["master"].layouts {
            Definitions::panel_ids(&layout.root, &mut ids);
        }
        assert!(!ids.contains(&"deploy".to_owned()) && ids.contains(&"usage".to_owned()));
        assert!(
            Definitions::check(&def).is_empty(),
            "{:?}",
            Definitions::check(&def)
        );
        def.retain_plugins(&[]);
        assert!(!def.panels.contains_key("usage"));
    }

    #[test]
    fn layers_merge_by_id_remove_entries_and_replace_layouts() {
        let user = layer(
            "dashboard.toml",
            r#"
[panels.usage]
remove = true

[panels.active]
title = "running"

[panels.mine]
title = "mine"
widget = "list"
source = "command:mine"
line = "{title}"

[sources.mine]
command = ["sh", "-c", "echo []"]
every = "5m"

[[views.master.layouts]]
when = "true"
root = { col = ["active", "mine"] }
"#,
        );
        let def = Definitions::load(&[default(), user]).unwrap();
        assert!(!def.panels.contains_key("usage"));
        assert_eq!(def.panels["active"].title, "running");
        assert_eq!(def.panels["active"].widget, "table");
        assert_eq!(def.views["master"].layouts.len(), 1);
        assert!(def.views["master"].panes.is_empty());
        let unknown = layer(
            "dashboard.toml",
            "[views.master]\npanes = [[\"active\", \"nope\"], \"done\"]\n",
        );
        let errors = Definitions::load(&[default(), unknown]).unwrap_err();
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("panes name panel \"nope\"")),
            "{errors:?}"
        );
        assert!(def.sources.contains_key("mine"));
    }

    #[test]
    fn an_inherited_marker_keeps_the_lower_buttons_and_appends_after_them() {
        let inherited = Definitions::load(&[default()]).unwrap().panels["work_buttons"]
            .buttons
            .clone();
        let custom = layer(
            "app.toml",
            "[panels.work_buttons]\nbuttons = [\"...\", { key = \"t\", label = \"Run e2e\", action = \"send_to_agent\", target = \"{source:rexomp_tab.task/meta.block}\", text = \"Run the e2e tests\" }]\n",
        );
        let def = Definitions::load(&[default(), custom]).unwrap();
        let buttons = &def.panels["work_buttons"].buttons;
        assert_eq!(buttons[..inherited.len()], inherited[..]);
        assert_eq!(
            buttons[inherited.len()..]
                .iter()
                .map(|button| button.label.as_str())
                .collect::<Vec<_>>(),
            ["Run e2e"]
        );
    }

    #[test]
    fn a_button_added_after_the_marker_cannot_reuse_an_inherited_key() {
        let clash = layer(
            "app.toml",
            "[panels.work_buttons]\nbuttons = [\n  \"...\",\n  { key = \"w\", label = \"Ship\", action = \"quit\" },\n]\n",
        );
        let text: Vec<String> = Definitions::load(&[default(), clash])
            .unwrap_err()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            text,
            ["app.toml:4: panels.work_buttons: key \"w\" is already used by an inherited button"]
        );
    }

    #[test]
    fn errors_name_the_file_line_and_problem() {
        let broken = layer(
            "dashboard.toml",
            "[panels.prs]\ntitle = \"PRs\"\nwidget = \"tabel\"\nsource = \"command:prs\"\n\n[panels.x]\nwidget = \"list\"\nsource = \"builtin:rexomp_tabs.active\"\nfilter = \"status ==\"\ncolor = \"red\"\n",
        );
        let errors = Definitions::load(&[default(), broken]).unwrap_err();
        let text: Vec<String> = errors.iter().map(ToString::to_string).collect();
        assert!(text.contains(&"dashboard.toml:10: panels.x: unknown field `color`, expected one of `title`, `widget`, `source`, `params`, `filter`, `sort`, `height`, `number_rows`, `empty`, `hide_when`, `overflow`, `header`, `footer`, `frame`, `border`, `title_style`, `icon`, `sections`, `filterable`, `keep`, `button_items`, `hint`, `header_row`, `columns`, `line`, `style`, `keys`, `row_action`, `row_icons`, `row_keys`, `group_by`, `groups`, `buttons`, `field`, `window`, `highlight`, `remove`".to_owned()), "{text:#?}");
        assert!(
            text.iter()
                .any(|e| e.starts_with("dashboard.toml:3: panels.prs: unknown widget \"tabel\"")),
            "{text:#?}"
        );
        assert!(
            text.iter().any(|e| e.starts_with(
                "dashboard.toml:4: panels.prs: source command:prs has no [sources.prs]"
            )),
            "{text:#?}"
        );
        let syntax =
            Definitions::load(&[default(), layer("dashboard.toml", "[panels.a\n")]).unwrap_err();
        assert_eq!(syntax[0].line, Some(1));
        let layout = Definitions::load(&[
            default(),
            layer(
                "dashboard.toml",
                "[[views.master.layouts]]\nwhen = \"width >\"\nroot = { col = [\"nope\"] }\n",
            ),
        ])
        .unwrap_err();
        let text: Vec<String> = layout.iter().map(ToString::to_string).collect();
        assert!(
            text.iter()
                .any(|e| e.contains("when: expression ends too early")),
            "{text:#?}"
        );
        assert!(
            text.iter()
                .any(|e| e.contains("layout names panel \"nope\"")),
            "{text:#?}"
        );
    }

    #[test]
    fn a_dropdown_button_takes_only_the_zed_tasks_source() {
        let buttons = layer(
            "dashboard.toml",
            "[panels.b]\nwidget = \"buttons\"\nbuttons = [\n  { key = \"t\", label = \"T\", action = \"dropdown\", source = \"plugin:zed/x\" },\n  { key = \"u\", label = \"U\", action = \"quit\", source = \"plugin:zed/tasks\" },\n]\n",
        );
        let errors = Definitions::load(&[default(), buttons]).unwrap_err();
        let text: Vec<String> = errors.iter().map(ToString::to_string).collect();
        assert!(
            text.iter()
                .any(|e| e.contains("dropdown source \"plugin:zed/x\": only plugin:zed/tasks")),
            "{text:#?}"
        );
        assert!(
            text.iter()
                .any(|e| e.contains("source is only for action dropdown, not \"quit\"")),
            "{text:#?}"
        );
    }

    #[test]
    fn a_toggle_filter_action_targets_an_existing_panel() {
        let buttons = layer(
            "dashboard.toml",
            "[panels.b]\nwidget = \"buttons\"\nbuttons = [\n  { key = \"h\", label = \"H\", action = \"toggle_filter\", target = \"active\" },\n  { key = \"n\", label = \"N\", action = \"toggle_filter\", target = \"nope\" },\n]\n",
        );
        let errors = Definitions::load(&[default(), buttons]).unwrap_err();
        let text: Vec<String> = errors.iter().map(ToString::to_string).collect();
        let targets: Vec<&String> = text
            .iter()
            .filter(|e| e.contains("toggle_filter target"))
            .collect();
        assert!(
            targets.len() == 1
                && targets[0].ends_with("toggle_filter target \"nope\" is not a panel"),
            "{text:#?}"
        );
    }
}
