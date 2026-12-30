//! The dashboard definition (§18.2, §18.3): TOML layers merged by id, validated with errors that
//! name the file and line, and compiled once for rendering. A definition is data only: no
//! recompilation is ever needed to change what the dashboard shows (P11).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use rexomp_domain::expr::Expr;
use serde::Deserialize;
use toml::Value;

use crate::format::Template;

mod check;
mod load;

/// The embedded default: the dashboard and the Work pane (§18.5).
pub const DEFAULT: &str = include_str!("default.toml");

/// The default with the panel of subagents, which only a project that shows it is told of.
pub(crate) const EMBEDDED: &str =
    concat!(include_str!("default.toml"), include_str!("subagents.toml"));

/// Built-in sources (§18.4), computed by the host from rexomp's state.
pub const BUILTINS: [&str; 25] = [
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
    "agent.subagents",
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

pub const ACTIONS: [&str; 16] = [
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
    "select",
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
    #[serde(default, skip)]
    pub warnings: Vec<String>,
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
    /// For a pane short on rows that is one list: the keyboard starts on its first row, without a
    /// Tab, and buttons take one line without a margin, the last ones left out when it is full.
    #[serde(default)]
    pub small: bool,
    /// Tables draw each row as a card while all their cards fit.
    #[serde(default)]
    pub card: Option<Card>,
}

/// A row on two lines beside an icon: a title with something at its right, then the known details.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Card {
    /// The row's field that names its icon.
    pub icon: String,
    /// The symbol in the place of an icon that has no image.
    pub symbols: BTreeMap<String, Segment>,
    pub title: Vec<Segment>,
    /// Right after the title, never cut.
    #[serde(default)]
    pub mark: Vec<Segment>,
    pub right: Vec<Segment>,
    /// Fields of the table's columns, shown and dropped as those are.
    pub details: Vec<String>,
    /// The one of `details` dropped after the others, whatever its column's `drop`.
    #[serde(default)]
    pub keep: Option<String>,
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
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub style: Option<StyleRule>,
    #[serde(default)]
    pub action: Option<ActionSpec>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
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

    pub fn actions(&self) -> Vec<Option<&ActionSpec>> {
        match self {
            Segments::Text(_) => vec![None],
            Segments::Parts(parts) => parts.iter().map(|p| p.action.as_ref()).collect(),
        }
    }

    pub fn kinds(&self) -> Vec<Option<&str>> {
        match self {
            Segments::Text(_) => vec![None],
            Segments::Parts(parts) => parts.iter().map(|p| p.kind.as_deref()).collect(),
        }
    }

    pub fn keys(&self) -> Vec<Option<&str>> {
        match self {
            Segments::Text(_) => vec![None],
            Segments::Parts(parts) => parts.iter().map(|p| p.key.as_deref()).collect(),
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
    pub title: Segments,
    pub widget: String,
    #[serde(default)]
    pub source: Option<String>,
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
    /// The first of `groups` has no heading, the others a dim rule: `3 closed ───`.
    #[serde(default)]
    pub group_rule: bool,
    #[serde(default)]
    pub buttons: Vec<Button>,
    #[serde(default)]
    pub buttons_align: Option<String>,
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
    #[serde(default)]
    pub zoom: bool,
    /// Asks first, with this templated question (`true` asks "Run it?").
    #[serde(default)]
    pub confirm: Option<Value>,
    /// Shown only when this expression holds (buttons).
    #[serde(default)]
    pub when: Option<String>,
    #[serde(default)]
    pub quit: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Button {
    #[serde(default)]
    pub id: Option<String>,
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
    pub zoom: bool,
    #[serde(default)]
    pub confirm: Option<Value>,
    #[serde(default)]
    pub when: Option<String>,
    #[serde(default)]
    pub quit: bool,
    /// Its color and icon (`editor`, `pr`, `remove`, …); `action` by default.
    #[serde(default)]
    pub kind: Option<String>,
    /// Hidden while this expression does not hold; its key does nothing.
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
    pub zoom: bool,
    #[serde(default)]
    pub confirm: Option<Value>,
    #[serde(default)]
    pub when: Option<String>,
    #[serde(default)]
    pub quit: bool,
}

impl RowIcon {
    pub fn spec(&self) -> ActionSpec {
        ActionSpec {
            action: self.action.clone(),
            target: self.target.clone(),
            text: self.text.clone(),
            command: self.command.clone(),
            pane: self.pane,
            zoom: self.zoom,
            confirm: self.confirm.clone(),
            when: self.when.clone(),
            quit: self.quit,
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
    pub zoom: bool,
    #[serde(default)]
    pub confirm: Option<Value>,
    #[serde(default)]
    pub quit: bool,
}

impl ButtonItems {
    pub fn spec(&self) -> ActionSpec {
        ActionSpec {
            action: self.action.clone(),
            target: self.target.clone(),
            text: self.text.clone(),
            command: self.command.clone(),
            pane: self.pane,
            zoom: self.zoom,
            confirm: self.confirm.clone(),
            when: None,
            quit: self.quit,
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
            zoom: self.zoom,
            confirm: self.confirm.clone(),
            when: self.when.clone(),
            quit: self.quit,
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

/// `dashboard.toml` and `projects/<project>.toml` under `dir` (§18.2).
pub fn files(dir: &Path, project: &str) -> Vec<PathBuf> {
    vec![
        dir.join("dashboard.toml"),
        dir.join("projects").join(format!("{project}.toml")),
    ]
}

#[cfg(test)]
mod tests;
