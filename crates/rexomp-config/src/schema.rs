//! Known keys and their types; validation turns a parsed TOML layer into a [`Tree`] of valid values.

use std::borrow::Cow;
use std::fmt;

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use crate::roles;
use crate::subagents::{Subagents, USE_BY_ROLE};
use crate::tree::{Layer, Node, Origin, Tree, Value};

pub(crate) enum Kind {
    Str,
    Bool,
    Int {
        min: i64,
        max: i64,
    },
    Enum(&'static [&'static str]),
    StrList,
    /// A non-empty list of settings roles.
    Roles,
    Table(Fields),
    /// An array of tables with these fields (`[[worktree.tasks.list]]`).
    TableList(Fields),
    /// `plugins`: the `enabled` list, then one free-form table per plugin, owned by that plugin.
    Plugins,
    /// `subagents`: the [`SUBAGENTS`] keys, then one [`SUBAGENT`] table per free name.
    Subagents,
}

impl Kind {
    /// The fixed keys of a section, for the kinds that are one.
    pub(crate) fn section(&self) -> Option<Fields> {
        match self {
            Kind::Table(fields) => Some(fields),
            Kind::Subagents => Some(SUBAGENTS),
            _ => None,
        }
    }
}

pub(crate) type Fields = &'static [(&'static str, Kind, &'static str, bool, &'static str)];

const RC1: &str = "1.0.0-rc.1";
const RC2: &str = "1.0.0-rc.2";
const V1_0_0: &str = "1.0.0";
const V1_1_0: &str = "1.1.0";
const V1_2_0: &str = "1.2.0";
const V1_5_0: &str = "1.5.0";
const V1_10_0: &str = "1.10.0";
const V1_25_0: &str = "1.25.0";
const V1_26_0: &str = "1.26.0";
const V1_29_0: &str = "1.29.0";
const V1_31_0: &str = "1.31.0";
const V1_47_0: &str = "1.47.0";
const V1_48_0: &str = "1.48.0";
const V1_53_0: &str = "1.53.0";
const V1_54_0: &str = "1.54.0";
const V1_56_0: &str = "1.56.0";
const V1_58_0: &str = "1.58.0";
const V1_59_0: &str = "1.59.0";
const V1_60_0: &str = "1.60.0";
const V1_61_0: &str = "1.61.0";
const V1_63_0: &str = "1.63.0";

pub const COLOR_THEMES: [&str; 10] = [
    "btop",
    "classic",
    "tokyo-night",
    "catppuccin-mocha",
    "gruvbox",
    "nord",
    "monochrome",
    "phosphor",
    "pistache",
    "light",
];

pub const PANEL_COLORS: [&str; 2] = ["single", "rainbow"];

const AGENT: Kind = Kind::Enum(&["omp", "claude", "codex", "agy"]);

const EFFORT: Kind = Kind::Enum(&["low", "medium", "high", "xhigh", "max"]);

const CODEX_EFFORT: Kind = Kind::Enum(&[
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
]);

const AGY_EFFORT: Kind = Kind::Enum(&["none", "low", "medium", "high", "xhigh", "max"]);

const USE: Kind = Kind::Enum(&["prefer", "only", "ask", "off", "native"]);

/// The fields of one `[subagents.<name>]` table.
pub(crate) const SUBAGENT: Fields = &[
    (
        "description",
        Kind::Str,
        V1_61_0,
        false,
        "What to hand it, in one sentence; required.",
    ),
    (
        "agent",
        AGENT,
        V1_61_0,
        false,
        "The coding agent it runs: omp, claude, codex or agy; required.",
    ),
    (
        "model",
        Kind::Str,
        V1_61_0,
        false,
        "Its model; defaults to the agent's own.",
    ),
    (
        "effort",
        Kind::Str,
        V1_61_0,
        false,
        "Its reasoning effort, one its agent and model accept; defaults to the agent's own.",
    ),
    (
        "write",
        Kind::Bool,
        V1_61_0,
        false,
        "Whether it may write, never more than its caller; false makes it read-only; defaults to true.",
    ),
    (
        "prompt",
        Kind::Str,
        V1_61_0,
        false,
        "Extra instructions for it.",
    ),
    (
        "enabled",
        Kind::Bool,
        V1_61_0,
        false,
        "Whether agents may use it; defaults to true.",
    ),
    (
        "roles",
        Kind::Roles,
        V1_63_0,
        false,
        "The roles that see it and may start it, among master, rexomp_tab (top-level rexompTabs only), child_tab, ask, setup, dashboard and trigger; defaults to every role.",
    ),
    (
        "explicit",
        Kind::Bool,
        V1_63_0,
        false,
        "true keeps agents from using it on their own: only when you, or a skill or instruction they are running, name it; defaults to false.",
    ),
];

/// One setting per settings role; `$note` completes the master's description.
macro_rules! roles {
    ($kind:expr, $since:expr, $simple:expr, $what:literal, $note:literal, $default:literal) => {
        roles!(@table $kind, $simple, $what,
            "master" => $since, "the master agent" $note, $default;
            "rexomp_tab" => $since, "the rexompTabs" "", $default;
            "child_tab" => V1_63_0, "the child rexompTabs" "", "the rexompTabs' value";
            "ask" => $since, "the ask agents" "", $default;
            "setup" => $since, "the setup agent" "", $default;
            "dashboard" => $since, "the dashboard agent" "", $default;
            "trigger" => $since, "the trigger agents" "", $default)
    };
    (@table $kind:expr, $simple:expr, $what:literal,
        $($role:literal => $since:expr, $who:literal $note:literal, $default:literal);+) => {
        Kind::Table(&[$((
            $role,
            $kind,
            $since,
            $simple,
            concat!($what, " of ", $who, $note, "; defaults to ", $default, "."),
        )),+])
    };
}

pub(crate) const SUBAGENTS: Fields = &[
    (
        "use",
        USE,
        V1_61_0,
        true,
        "When agents hand work to the subagents you define ([subagents.<name>]; ask rx-config for one): prefer (whenever a description fits), only (the same, and the agent's own subagents are refused), ask (when you ask for it), off, or native (the agent's own subagents do the work, yours only when named); defaults to prefer.",
    ),
    (
        USE_BY_ROLE,
        roles!(
            USE,
            V1_63_0,
            true,
            "Subagent policy",
            " (same values as subagents.use)",
            "subagents.use"
        ),
        V1_63_0,
        false,
        "When agents hand work to subagents, by role.",
    ),
];

const TIMEOUT: Kind = Kind::Int {
    min: 1,
    max: 600_000,
};

pub(crate) const ROOT: Fields = &[
    (
        "user",
        Kind::Table(&[
            (
                "name",
                Kind::Str,
                RC1,
                true,
                "Your name as the agents address you; defaults to \"the user\".",
            ),
            (
                "language",
                Kind::Str,
                RC1,
                true,
                "Language the agents answer in; defaults to English.",
            ),
        ]),
        RC1,
        false,
        "Who you are, for the agents' prompts.",
    ),
    (
        "agent",
        Kind::Table(&[
            (
                "kind",
                AGENT,
                V1_48_0,
                true,
                "The coding agent rexomp runs; defaults to the first of omp and claude installed, else omp; codex and agy (Google's Antigravity CLI) are never picked by default.",
            ),
            (
                "master",
                AGENT,
                V1_60_0,
                true,
                "The coding agent of the master agent; defaults to agent.kind.",
            ),
            (
                "rexomp_tab",
                AGENT,
                V1_60_0,
                true,
                "The coding agent of the rexompTabs; defaults to agent.kind.",
            ),
            (
                "child_tab",
                AGENT,
                V1_63_0,
                true,
                "The coding agent of the child rexompTabs; defaults to the rexompTabs' value.",
            ),
            (
                "ask",
                AGENT,
                V1_60_0,
                true,
                "The coding agent of the ask agents; defaults to agent.kind.",
            ),
            (
                "setup",
                AGENT,
                V1_60_0,
                true,
                "The coding agent of the setup agent; defaults to agent.kind.",
            ),
            (
                "dashboard",
                AGENT,
                V1_60_0,
                true,
                "The coding agent of the dashboard agent; defaults to agent.kind.",
            ),
            (
                "trigger",
                AGENT,
                V1_60_0,
                true,
                "The coding agent of the trigger agents; defaults to agent.kind.",
            ),
        ]),
        V1_48_0,
        false,
        "The coding agent rexomp runs, for every role or one of them.",
    ),
    (
        "agents",
        Kind::Table(&[
            (
                "claude",
                Kind::Table(&[
                    (
                        "models",
                        roles!(
                            Kind::Str,
                            V1_48_0,
                            false,
                            "Claude Code model",
                            " (alias or id)",
                            "Claude Code's"
                        ),
                        V1_48_0,
                        false,
                        "Claude Code models rexomp uses, by role.",
                    ),
                    (
                        "effort",
                        roles!(
                            EFFORT,
                            V1_48_0,
                            true,
                            "Claude Code effort",
                            "",
                            "Claude Code's"
                        ),
                        V1_48_0,
                        false,
                        "Claude Code effort levels rexomp uses, by role.",
                    ),
                ]),
                V1_48_0,
                false,
                "Claude Code, for the roles it runs.",
            ),
            (
                "codex",
                Kind::Table(&[
                    (
                        "models",
                        roles!(Kind::Str, V1_58_0, false, "Codex model", "", "Codex's"),
                        V1_58_0,
                        false,
                        "Codex models rexomp uses, by role.",
                    ),
                    (
                        "effort",
                        roles!(
                            CODEX_EFFORT,
                            V1_58_0,
                            true,
                            "Codex reasoning effort",
                            "",
                            "Codex's"
                        ),
                        V1_58_0,
                        false,
                        "Codex reasoning efforts rexomp uses, by role.",
                    ),
                    (
                        "sandbox",
                        Kind::Enum(&["workspace-write", "danger-full-access"]),
                        V1_58_0,
                        true,
                        "What the commands Codex runs may write: workspace-write (rexomp's state, plus a rexompTab's worktree and its git data, or rexomp's config for the other roles, which only read the checkout) or danger-full-access (everything); defaults to workspace-write.",
                    ),
                ]),
                V1_58_0,
                false,
                "Codex, for the roles it runs.",
            ),
            (
                "agy",
                Kind::Table(&[
                    (
                        "models",
                        roles!(
                            Kind::Str,
                            V1_59_0,
                            false,
                            "Antigravity CLI model",
                            "",
                            "agy's"
                        ),
                        V1_59_0,
                        false,
                        "Antigravity CLI models rexomp uses, by role.",
                    ),
                    (
                        "effort",
                        roles!(
                            AGY_EFFORT,
                            V1_59_0,
                            true,
                            "Antigravity CLI reasoning effort",
                            "",
                            "agy's"
                        ),
                        V1_59_0,
                        false,
                        "Antigravity CLI reasoning efforts rexomp uses, by role.",
                    ),
                ]),
                V1_59_0,
                false,
                "The Antigravity CLI, for the roles it runs.",
            ),
        ]),
        V1_48_0,
        false,
        "Settings of each coding agent.",
    ),
    (
        "models",
        Kind::Table(&[
            (
                "master",
                Kind::Str,
                RC1,
                false,
                "omp model role of the master agent; defaults to @rexomp.",
            ),
            (
                "rexomp_tab",
                Kind::Str,
                RC1,
                false,
                "omp model role of the rexompTabs; defaults to @rexomp-tab.",
            ),
            (
                "child_tab",
                Kind::Str,
                V1_63_0,
                false,
                "omp model role of the child rexompTabs; defaults to the rexompTabs' value.",
            ),
            (
                "ask",
                Kind::Str,
                RC1,
                false,
                "omp model role of the ask agents; defaults to @rexomp-ask.",
            ),
            (
                "setup",
                Kind::Str,
                RC1,
                false,
                "omp model role of the setup agent; defaults to @rexomp-setup, else omp's default model.",
            ),
            (
                "dashboard",
                Kind::Str,
                RC1,
                false,
                "omp model role of the dashboard agent; defaults to @rexomp-dashboard, else omp's default model.",
            ),
            (
                "trigger",
                Kind::Str,
                V1_29_0,
                false,
                "omp model role of the trigger agents; defaults to @rexomp-trigger, else omp's default model.",
            ),
        ]),
        RC1,
        false,
        "omp model roles rexomp uses, each only when the role exists in omp.",
    ),
    (
        "spawn",
        Kind::Table(&[
            (
                "branch_template",
                Kind::Str,
                RC1,
                false,
                "Template of a new rexompTab's branch name; defaults to {slug}.",
            ),
            (
                "ready_worktree",
                Kind::Bool,
                V1_54_0,
                true,
                "true keeps one worktree per project prepared ahead (on the default base, init run) that the next spawn takes, so spawn starts faster; defaults to false: every spawn creates its worktree.",
            ),
            (
                "worktree",
                Kind::Bool,
                V1_56_0,
                true,
                "Whether each rexompTab gets its own git worktree and branch; false runs it in the main checkout with no branch or PR; defaults to true.",
            ),
        ]),
        RC1,
        false,
        "How new rexompTabs are spawned.",
    ),
    // Shared with rexomp 0.x, same meaning: the personas plugin's name of a persona.
    (
        "persona",
        Kind::Table(&[(
            "name",
            Kind::Str,
            RC1,
            false,
            "Persona of the personas plugin the agents take on; empty for none.",
        )]),
        RC1,
        false,
        "The persona the agents take on.",
    ),
    (
        "rexomp_tab",
        Kind::Table(&[(
            "respawn_note",
            Kind::Enum(&["silent", "message"]),
            RC1,
            true,
            "How a reopened rexompTab gets its note: silent joins the context, message starts a turn; defaults to silent.",
        )]),
        RC1,
        false,
        "How rexompTabs behave.",
    ),
    (
        "inbox",
        Kind::Table(&[(
            "on_open",
            Kind::Enum(&["hold", "deliver"]),
            RC1,
            true,
            "Pings waiting when a master opens: hold adds them without a turn, deliver starts one; defaults to hold.",
        )]),
        RC1,
        false,
        "How pings reach a master.",
    ),
    (
        "wrap",
        Kind::Table(&[
            (
                "delivery",
                Kind::Enum(&["pr", "trunk"]),
                V1_26_0,
                true,
                "How rexompTabs deliver work: pr (open a pull request, wrap once merged) or trunk (merge into main and push); defaults to pr.",
            ),
            (
                "instructions",
                Kind::Str,
                V1_26_0,
                false,
                "Extra delivery instructions added to the rexompTab prompt; defaults to none.",
            ),
        ]),
        V1_26_0,
        false,
        "How rexompTabs deliver and wrap their work.",
    ),
    (
        "worktree",
        Kind::Table(&[
            (
                "location",
                Kind::Enum(&["auto", "sibling", "zed"]),
                RC1,
                true,
                "Where new worktrees go: auto follows the project's Zed settings, sibling next to the root, zed in Zed's layout; defaults to auto.",
            ),
            (
                "dir",
                Kind::Str,
                RC1,
                false,
                "Base directory of either layout, with ~ or relative to the root.",
            ),
            (
                "tasks",
                Kind::Table(&[
                    (
                        "zed_tasks",
                        Kind::Str,
                        RC1,
                        false,
                        "Path to Zed's tasks.json whose tasks show in the Work pane; defaults to the worktree's .zed/tasks.json.",
                    ),
                    (
                        "pinned",
                        Kind::StrList,
                        RC1,
                        false,
                        "Labels of the tasks bound to keys 1–9 in the Work pane.",
                    ),
                    (
                        "list",
                        Kind::TableList(&[
                            ("label", Kind::Str, RC1, false, "Name of the task."),
                            ("command", Kind::Str, RC1, false, "Program the task runs."),
                            (
                                "args",
                                Kind::StrList,
                                RC1,
                                false,
                                "Arguments of the command.",
                            ),
                            (
                                "cwd",
                                Kind::Str,
                                RC1,
                                false,
                                "Directory the task runs in, relative to the worktree.",
                            ),
                        ]),
                        RC1,
                        false,
                        "Your own tasks, shown in the Work pane with Zed's.",
                    ),
                ]),
                RC1,
                false,
                "Tasks shown in the Work pane.",
            ),
        ]),
        RC1,
        false,
        "Where worktrees go and the tasks they run.",
    ),
    (
        "editor",
        Kind::Table(&[
            (
                "command",
                Kind::Str,
                RC1,
                false,
                "Command that opens the editor, run without a shell; unset: zed on PATH, else Zed.app's cli.",
            ),
            (
                "name",
                Kind::Str,
                RC1,
                false,
                "Label of the editor; unset: derived from the program.",
            ),
        ]),
        RC1,
        false,
        "The editor the Work pane opens.",
    ),
    (
        "timeouts",
        Kind::Table(&[
            (
                "rex_ms",
                TIMEOUT,
                RC1,
                false,
                "Deadline of Rex calls, in ms; defaults to 3000.",
            ),
            (
                "git_ms",
                TIMEOUT,
                RC1,
                false,
                "Deadline of git commands, in ms; defaults to 5000.",
            ),
            (
                "git_worktree_ms",
                TIMEOUT,
                RC1,
                false,
                "Deadline of git worktree commands, in ms; defaults to 60000.",
            ),
            (
                "fetch_interactive_ms",
                TIMEOUT,
                RC1,
                false,
                "Deadline of a fetch you wait for, in ms; defaults to 3000.",
            ),
            (
                "fetch_background_ms",
                TIMEOUT,
                RC1,
                false,
                "Deadline of a background fetch, in ms; defaults to 30000.",
            ),
            (
                "git_status_ms",
                TIMEOUT,
                V1_47_0,
                false,
                "Deadline of a worktree's git status (review, Work pane, dashboard), in ms; defaults to 30000.",
            ),
            (
                "gh_ms",
                TIMEOUT,
                RC1,
                false,
                "Deadline of gh calls, in ms; defaults to 5000.",
            ),
            (
                "omp_config_ms",
                TIMEOUT,
                RC1,
                false,
                "Deadline of reading omp's config, in ms; defaults to 5000.",
            ),
        ]),
        RC1,
        false,
        "Deadlines of external calls, in milliseconds.",
    ),
    (
        "ui",
        Kind::Table(&[
            (
                "button_style",
                Kind::Enum(&["two-tone", "left-bar", "outline", "marker"]),
                V1_10_0,
                true,
                "Design of the buttons: two-tone, left-bar, outline or marker; defaults to two-tone.",
            ),
            (
                "button_compact",
                Kind::Enum(&["auto", "always", "never"]),
                V1_25_0,
                true,
                "One-row compact buttons: auto (when a bar does not fit on one line), always or never; defaults to auto.",
            ),
            (
                "button_images",
                Kind::Bool,
                V1_31_0,
                true,
                "Buttons drawn as images in terminals with kitty graphics (Rex, Ghostty, kitty), two-tone, left-bar and marker designs; false keeps text buttons; defaults to true.",
            ),
            (
                "icons",
                Kind::Bool,
                RC1,
                true,
                "Nerd Font icons in the chrome; false shows the key letter instead; defaults to true.",
            ),
            (
                "tab_pr_emoji",
                Kind::Bool,
                V1_53_0,
                true,
                "PR state emoji in rexompTab tab names (🔀 merged, ⏳ checks running, ✅ ready to merge); false keeps plain names; defaults to true.",
            ),
            (
                "color_theme",
                Kind::Enum(&COLOR_THEMES),
                V1_2_0,
                true,
                "Color theme of the dashboard and panes; defaults to btop.",
            ),
            (
                "panel_colors",
                Kind::Enum(&PANEL_COLORS),
                V1_2_0,
                true,
                "One border color for every panel, or a color per panel; defaults to single.",
            ),
            (
                "screensaver",
                Kind::Table(&[
                    (
                        "enabled",
                        Kind::Bool,
                        RC1,
                        true,
                        "Shows the screensaver when idle; defaults to true.",
                    ),
                    (
                        "idle_minutes",
                        Kind::Int { min: 1, max: 1440 },
                        RC1,
                        false,
                        "Idle minutes before the screensaver starts; defaults to 10.",
                    ),
                ]),
                RC1,
                false,
                "The screensaver shown when idle.",
            ),
            (
                "work_band",
                Kind::Bool,
                RC1,
                true,
                "Adds the Work pane band to a rexompTab's Rex tab; defaults to true.",
            ),
            (
                "subagent_pane_percent",
                Kind::Int { min: 10, max: 50 },
                V1_0_0,
                false,
                "Width of the subagent column beside an agent pane, in percent of the tab; never under 30 columns; defaults to 18.",
            ),
            (
                "subagent_layout",
                Kind::Enum(&["auto", "column", "top"]),
                V1_5_0,
                true,
                "Where subagent panes open: a column beside the agent pane, a strip above it, or auto (the strip in tabs under 240 columns); defaults to auto.",
            ),
            (
                "subagent_view",
                Kind::Enum(&["auto", "panel", "panes"]),
                V1_61_0,
                true,
                "How subagents show: panel (one panel lists them all), panes (a pane for each of the agent's own subagents) or auto (the panel once you define a subagent, else panes); defaults to auto.",
            ),
        ]),
        RC1,
        false,
        "Look of the dashboard and panes.",
    ),
    (
        "subagents",
        Kind::Subagents,
        V1_61_0,
        false,
        "Agents of any kind and model that your agents hand work to.",
    ),
    (
        "plugins",
        Kind::Plugins,
        RC1,
        false,
        "Enabled plugins and each plugin's own settings.",
    ),
    (
        "ask",
        Kind::Table(&[(
            "enabled",
            Kind::Bool,
            V1_1_0,
            true,
            "Enables /rx-ask and rexomp ask, an ask agent in its own tab opened only on demand; defaults to false.",
        )]),
        V1_1_0,
        false,
        "The ask agent, in its own tab.",
    ),
    (
        "update",
        Kind::Table(&[(
            "auto",
            Kind::Bool,
            RC2,
            true,
            "Checks for a new release in the background at every launch; defaults to true. REXOMP_NO_UPDATE=1 also turns it off.",
        )]),
        RC2,
        false,
        "Self-update of an installed rexomp.",
    ),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInfo {
    pub path: String,
    pub since: &'static str,
    pub simple: bool,
    pub choice: Choice,
    pub description: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Text,
    Bool,
    Enum(&'static [&'static str]),
    Other,
}

pub fn keys() -> Vec<KeyInfo> {
    collect_keys(ROOT, "")
}

fn collect_keys(fields: Fields, prefix: &str) -> Vec<KeyInfo> {
    fields
        .iter()
        .flat_map(
            |(name, kind, since, simple, description)| match kind.section() {
                Some(nested) => collect_keys(nested, &join(prefix, name)),
                None => vec![KeyInfo {
                    path: join(prefix, name),
                    since,
                    simple: *simple,
                    choice: to_choice(kind),
                    description,
                }],
            },
        )
        .collect()
}

fn to_choice(kind: &Kind) -> Choice {
    match kind {
        Kind::Str => Choice::Text,
        Kind::Bool => Choice::Bool,
        Kind::Enum(values) => Choice::Enum(values),
        _ => Choice::Other,
    }
}

/// Settings of rexomp 0.x that share its config file; rexomp ignores them without a warning.
const LEGACY: &[&str] = &[
    "notion",
    "assistant",
    "screensaver",
    "work",
    "preview",
    "worktree.init",
    "worktree.init_pane_percent",
    "ui.main_tab_prefix",
    "run",
    "github",
    "templates",
    "prompts",
];

/// The settings of an agent removed in 1.60.0.
const REMOVED: &str = "agents.command";

/// The kind at a dotted path, for env values (`plugins.<name>.*` is free-form, so unknown).
pub(crate) fn kind_at(path: &[String]) -> Option<&'static Kind> {
    let (first, rest) = path.split_first()?;
    let mut kind = field(ROOT, first)?;
    for segment in rest {
        kind = match kind {
            Kind::Table(fields) => field(fields, segment)?,
            Kind::Plugins if segment == "enabled" => &Kind::StrList,
            Kind::Subagents => field(SUBAGENTS, segment).unwrap_or(&Kind::Table(SUBAGENT)),
            _ => return None,
        };
    }
    Some(kind)
}

/// Whether `subagents.<name>` is a subagent rather than a setting.
pub(crate) fn is_subagent(name: &str) -> bool {
    field(SUBAGENTS, name).is_none()
}

fn field(fields: Fields, name: &str) -> Option<&'static Kind> {
    fields
        .iter()
        .find(|(key, _, _, _, _)| *key == name)
        .map(|(_, kind, _, _, _)| kind)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    /// A rexomp 0.x setting, ignored.
    Note,
    Warning,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub origin: Option<Origin>,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let severity = match self.severity {
            Severity::Note => "note",
            Severity::Warning => "warning",
            Severity::Error => "error",
        };
        match &self.origin {
            Some(origin) => write!(f, "{origin}: {severity}: {}", self.message),
            None => write!(f, "{severity}: {}", self.message),
        }
    }
}

/// One layer being validated: its text locates spans, and diagnostics accumulate.
pub(crate) struct Check<'a> {
    pub layer: Layer,
    pub text: &'a str,
    pub diagnostics: &'a mut Vec<Diagnostic>,
}

impl Check<'_> {
    pub(crate) fn origin(&self, offset: Option<usize>) -> Origin {
        Origin {
            layer: self.layer.clone(),
            at: offset.map(|offset| line_col(self.text, offset)),
        }
    }

    pub(crate) fn report(&mut self, severity: Severity, offset: Option<usize>, message: String) {
        let origin = Some(self.origin(offset));
        self.diagnostics.push(Diagnostic {
            severity,
            origin,
            message,
        });
    }

    fn offset<T>(&self, spanned: &Spanned<T>) -> Option<usize> {
        (!self.text.is_empty()).then(|| spanned.span().start)
    }

    /// Validates a table against `fields`; unknown keys warn, invalid values are dropped with an error.
    /// `projects` at the root is left to the caller.
    pub(crate) fn table(&mut self, table: &DeTable<'_>, fields: Fields, path: &str) -> Tree {
        let mut tree = Tree::new();
        for (key, value) in in_file_order(table) {
            let name = key.get_ref().as_ref();
            if path.is_empty() && ["projects", "v"].contains(&name) {
                continue;
            }
            let full = join(path, name);
            let at = self.offset(key);
            if full == "subagents" && matches!(self.layer, Layer::Repo(_)) {
                self.report(
                    Severity::Warning,
                    at,
                    "`subagents` is not read from the repo's shared file, since a subagent sends code to a provider; define it in your own config, ignored".to_owned(),
                );
                continue;
            }
            match fields.iter().find(|(field, _, _, _, _)| *field == name) {
                Some((_, kind, _, _, _)) => {
                    if let Some(node) = self.value(value, kind, &full) {
                        tree.insert(name.to_owned(), node);
                    }
                }
                None if LEGACY.contains(&full.as_str()) => self.report(
                    Severity::Note,
                    at,
                    format!("`{full}` is a rexomp 0.x setting, ignored"),
                ),
                None if full == REMOVED => self.report(
                    Severity::Warning,
                    at,
                    format!("`{full}`: the `command` agent was removed in rexomp 1.60.0, ignored"),
                ),
                None if path.strip_prefix("subagents.") == Some(USE_BY_ROLE) => self.report(
                    Severity::Error,
                    at,
                    format!("`{full}`: {}; ignored", roles::unknown()),
                ),
                None => self.report(
                    Severity::Warning,
                    at,
                    format!("unknown key `{full}`, ignored"),
                ),
            }
        }
        tree
    }

    pub(crate) fn value(
        &mut self,
        value: &Spanned<DeValue<'_>>,
        kind: &Kind,
        path: &str,
    ) -> Option<Node> {
        let at = self.offset(value);
        let checked = match (kind, value.get_ref()) {
            (Kind::Str, DeValue::String(text)) => Ok(Value::String(text.to_string())),
            (Kind::Bool, DeValue::Boolean(flag)) => Ok(Value::Boolean(*flag)),
            (Kind::Int { min, max }, DeValue::Integer(number)) => {
                match i64::from_str_radix(number.as_str(), number.radix()) {
                    Ok(number) if (*min..=*max).contains(&number) => Ok(Value::Integer(number)),
                    _ => Err(format!("expected an integer from {min} to {max}")),
                }
            }
            (Kind::Enum(allowed), DeValue::String(text)) if allowed.contains(&text.as_ref()) => {
                Ok(Value::String(text.to_string()))
            }
            (Kind::Enum(allowed), _) => Err(format!("expected one of {}", allowed.join(", "))),
            (Kind::StrList, DeValue::Array(items)) => items
                .iter()
                .map(|item| match item.get_ref() {
                    DeValue::String(text) => Ok(Value::String(text.to_string())),
                    _ => Err("expected an array of strings".to_owned()),
                })
                .collect::<Result<_, _>>()
                .map(Value::Array),
            (Kind::Roles, DeValue::Array(items)) => items
                .iter()
                .map(|item| match item.get_ref() {
                    DeValue::String(text) => Ok(text.as_ref()),
                    _ => Err(roles::expected()),
                })
                .collect::<Result<Vec<_>, _>>()
                .and_then(|names| {
                    roles::check(&names)?;
                    Ok(Value::Array(
                        names
                            .into_iter()
                            .map(|name| Value::String(name.to_owned()))
                            .collect(),
                    ))
                }),
            (Kind::Roles, _) => Err(roles::expected()),
            (Kind::Table(fields), DeValue::Table(table)) => {
                Ok(Value::Table(self.table(table, fields, path)))
            }
            (Kind::Plugins, DeValue::Table(table)) => Ok(Value::Table(self.plugins(table))),
            (Kind::Subagents, DeValue::Table(table)) => Ok(Value::Table(self.subagents(table))),
            (Kind::TableList(fields), DeValue::Array(items)) => items
                .iter()
                .map(|item| match item.get_ref() {
                    DeValue::Table(table) => Ok(Value::Table(self.table(table, fields, path))),
                    _ => Err("expected an array of tables".to_owned()),
                })
                .collect::<Result<_, _>>()
                .map(Value::Array),
            (Kind::TableList(_), _) => Err("expected an array of tables".to_owned()),
            (Kind::Str, _) => Err("expected a string".to_owned()),
            (Kind::Bool, _) => Err("expected a boolean".to_owned()),
            (Kind::Int { .. }, _) => Err("expected an integer".to_owned()),
            (Kind::StrList, _) => Err("expected an array of strings".to_owned()),
            (Kind::Table(_) | Kind::Plugins | Kind::Subagents, _) => {
                Err("expected a table".to_owned())
            }
        };
        match checked {
            Ok(checked) => Some(Node {
                value: checked,
                origin: self.origin(at),
            }),
            // Kept, so that starting the agent it names is refused rather than given to another one.
            Err(expected)
                if path.starts_with("agent.")
                    && let DeValue::String(name) = value.get_ref() =>
            {
                let removed = if name == "command" {
                    " (removed in rexomp 1.60.0)"
                } else {
                    ""
                };
                self.report(
                    Severity::Error,
                    at,
                    format!(
                        "`{path}`: {expected}, found {name:?}{removed}; no agent starts from it"
                    ),
                );
                Some(Node {
                    value: Value::String(name.to_string()),
                    origin: self.origin(at),
                })
            }
            Err(expected) => {
                let found = match (kind, value.get_ref()) {
                    (Kind::Roles, DeValue::Array(items)) => {
                        let items: Vec<_> =
                            items.iter().map(|item| describe(item.get_ref())).collect();
                        format!("[{}]", items.join(", ")).into()
                    }
                    (_, value) => describe(value),
                };
                let subagent = path
                    .strip_prefix("subagents.")
                    .and_then(|rest| rest.split('.').next())
                    .is_some_and(is_subagent);
                let outcome = if subagent {
                    "the subagent is off until this is fixed"
                } else {
                    "value ignored"
                };
                self.report(
                    Severity::Error,
                    at,
                    format!("`{path}`: {expected}, found {found}; {outcome}"),
                );
                None
            }
        }
    }

    fn subagents(&mut self, table: &DeTable<'_>) -> Tree {
        let mut tree = Tree::new();
        for (key, value) in in_file_order(table) {
            let name = key.get_ref().as_ref();
            let path = join("subagents", name);
            let at = self.offset(key);
            if let Some(kind) = field(SUBAGENTS, name) {
                if let Some(node) = self.value(value, kind, &path) {
                    tree.insert(name.to_owned(), node);
                }
                continue;
            }
            if let Err(reason) = Subagents::check_name(name) {
                self.report(Severity::Error, at, format!("`{path}`: {reason}; ignored"));
                continue;
            }
            let DeValue::Table(fields) = value.get_ref() else {
                self.report(
                    Severity::Error,
                    self.offset(value),
                    format!(
                        "`{path}`: expected a subagent's table (the only settings here are `use` and `{USE_BY_ROLE}`), found {}; ignored",
                        describe(value.get_ref())
                    ),
                );
                continue;
            };
            let value = Value::Table(self.subagent(fields, &path));
            let origin = self.origin(at);
            tree.insert(name.to_owned(), Node { value, origin });
        }
        tree
    }

    fn subagent(&mut self, table: &DeTable<'_>, path: &str) -> Tree {
        let mut tree = Tree::new();
        let reported = self.diagnostics.len();
        for (key, value) in in_file_order(table) {
            let name = key.get_ref().as_ref();
            let Some(kind) = field(SUBAGENT, name) else {
                let known: Vec<&str> = SUBAGENT.iter().map(|(field, ..)| *field).collect();
                self.report(
                    Severity::Error,
                    self.offset(key),
                    format!(
                        "`{path}.{name}`: unknown field (expected {}); the subagent is off until this is fixed",
                        known.join(", ")
                    ),
                );
                continue;
            };
            if let Some(node) = self.value(value, kind, &join(path, name)) {
                tree.insert(name.to_owned(), node);
            }
        }
        // A mistyped `write = false` must not leave a subagent that writes, nor a mistyped agent
        // the one of a lower layer.
        if self.diagnostics.len() > reported {
            for name in ["enabled", "write"] {
                let node = Node {
                    value: Value::Boolean(false),
                    origin: self.origin(None),
                };
                tree.insert(name.to_owned(), node);
            }
        }
        tree
    }

    fn plugins(&mut self, table: &DeTable<'_>) -> Tree {
        let mut tree = Tree::new();
        for (key, value) in in_file_order(table) {
            let name = key.get_ref().as_ref();
            let at = self.offset(key);
            if name == "enabled" {
                if let Some(node) = self.value(value, &Kind::StrList, "plugins.enabled") {
                    tree.insert(name.to_owned(), node);
                }
                continue;
            }
            let path = join("plugins", name);
            let DeValue::Table(settings) = value.get_ref() else {
                self.report(
                    Severity::Error,
                    self.offset(value),
                    format!(
                        "`{path}`: expected a table, found {}; value ignored",
                        describe(value.get_ref())
                    ),
                );
                continue;
            };
            let mut plugin = Tree::new();
            for (key, value) in in_file_order(settings) {
                let setting = key.get_ref().as_ref();
                let value = self.opaque(value);
                plugin.insert(setting.to_owned(), value);
            }
            tree.insert(
                name.to_owned(),
                Node {
                    value: Value::Table(plugin),
                    origin: self.origin(at),
                },
            );
        }
        tree
    }

    /// A plugin's own setting, kept as is: the plugin validates it.
    fn opaque(&self, value: &Spanned<DeValue<'_>>) -> Node {
        Node {
            value: opaque_value(value.get_ref(), self),
            origin: self.origin(self.offset(value)),
        }
    }
}

fn opaque_value(value: &DeValue<'_>, check: &Check<'_>) -> Value {
    match value {
        DeValue::String(text) => Value::String(text.to_string()),
        DeValue::Integer(number) => i64::from_str_radix(number.as_str(), number.radix())
            .map(Value::Integer)
            .unwrap_or_else(|_| Value::String(number.to_string())),
        DeValue::Float(number) => number
            .as_str()
            .replace('_', "")
            .parse()
            .map(Value::Float)
            .unwrap_or_else(|_| Value::String(number.to_string())),
        DeValue::Boolean(flag) => Value::Boolean(*flag),
        DeValue::Datetime(datetime) => Value::Datetime(datetime.to_string()),
        DeValue::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| opaque_value(item.get_ref(), check))
                .collect(),
        ),
        DeValue::Table(table) => Value::Table(
            table
                .iter()
                .map(|(key, value)| (key.get_ref().to_string(), check.opaque(value)))
                .collect(),
        ),
    }
}

fn describe(value: &DeValue<'_>) -> Cow<'static, str> {
    match value {
        DeValue::String(text) => format!("{text:?}").into(),
        DeValue::Integer(number) => number.to_string().into(),
        DeValue::Float(number) => number.to_string().into(),
        DeValue::Boolean(flag) => flag.to_string().into(),
        other => other.type_str().into(),
    }
}

/// Entries sorted by position, so diagnostics and merges follow the file.
pub(crate) fn in_file_order<'t, 'i>(
    table: &'t DeTable<'i>,
) -> Vec<(&'t Spanned<Cow<'i, str>>, &'t Spanned<DeValue<'i>>)> {
    let mut entries: Vec<_> = table.iter().collect();
    entries.sort_by_key(|(key, _)| key.span().start);
    entries
}

fn join(path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_owned()
    } else {
        format!("{path}.{key}")
    }
}

/// 1-based line and column (in characters) of a byte offset.
fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let before = text.get(..offset).unwrap_or(text);
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |line| line.chars().count())
        + 1;
    (line, column)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_counts_lines_and_characters() {
        let text = "a = 1\nbé = 2\n";
        assert_eq!(line_col(text, 0), (1, 1));
        assert_eq!(line_col(text, 6), (2, 1));
        assert_eq!(line_col(text, text.find('=').unwrap()), (1, 3));
        assert_eq!(line_col(text, text.rfind('=').unwrap()), (2, 4));
    }

    #[test]
    fn kind_at_follows_tables_and_stops_at_plugin_settings() {
        let path = |p: &str| p.split('.').map(str::to_owned).collect::<Vec<_>>();
        assert!(matches!(kind_at(&path("user.name")), Some(Kind::Str)));
        assert!(matches!(
            kind_at(&path("timeouts.rex_ms")),
            Some(Kind::Int { .. })
        ));
        assert!(matches!(
            kind_at(&path("plugins.enabled")),
            Some(Kind::StrList)
        ));
        assert!(kind_at(&path("plugins.deploy.env")).is_none());
        assert!(kind_at(&path("user.nope")).is_none());
    }

    #[test]
    fn keys_lists_leaves_with_their_choice_and_version() {
        let all = keys();
        let entry = |path: &str| all.iter().find(|key| key.path == path).cloned();
        assert_eq!(
            entry("user.name"),
            Some(KeyInfo {
                path: "user.name".to_owned(),
                since: "1.0.0-rc.1",
                simple: true,
                choice: Choice::Text,
                description: "Your name as the agents address you; defaults to \"the user\".",
            })
        );
        assert_eq!(
            entry("ui.icons").map(|key| (key.since, key.choice)),
            Some(("1.0.0-rc.1", Choice::Bool))
        );
        assert_eq!(
            entry("worktree.location").map(|key| (key.since, key.choice)),
            Some(("1.0.0-rc.1", Choice::Enum(&["auto", "sibling", "zed"])))
        );
        assert_eq!(entry("plugins").map(|key| key.choice), Some(Choice::Other));
        assert!(entry("ui.screensaver.enabled").is_some());
        assert!(entry("ui.screensaver").is_none());
        assert!(
            entry("worktree.tasks.zed_tasks")
                .is_some_and(|key| key.description.contains("Zed's tasks.json"))
        );
        assert!(all.iter().all(|key| !key.description.is_empty()));
    }

    #[test]
    fn every_per_role_table_has_the_settings_roles_and_a_child_names_its_fallback() {
        let all = keys();
        for table in [
            "agent",
            "models",
            "agents.claude.models",
            "agents.claude.effort",
            "agents.codex.models",
            "agents.codex.effort",
            "agents.agy.models",
            "agents.agy.effort",
            "subagents.use_by_role",
        ] {
            let of_table = |key: &&KeyInfo| {
                key.path
                    .strip_prefix(table)
                    .and_then(|rest| rest.strip_prefix('.'))
                    .is_some_and(|role| role != "kind" && !role.contains('.'))
            };
            let roles: Vec<&str> = all
                .iter()
                .filter(of_table)
                .filter_map(|key| key.path.rsplit('.').next())
                .collect();
            assert_eq!(roles, crate::SETTINGS_ROLES, "{table}");
            let child = all
                .iter()
                .find(|key| key.path == format!("{table}.child_tab"))
                .unwrap();
            assert_eq!(child.since, "1.63.0", "{table}");
            assert!(
                child
                    .description
                    .ends_with("; defaults to the rexompTabs' value."),
                "{table}: {}",
                child.description
            );
        }
    }

    #[test]
    fn simple_keys_are_every_bool_and_enum_plus_the_user_name_and_language() {
        keys().iter().for_each(|key| {
            let expected = matches!(key.choice, Choice::Bool | Choice::Enum(_))
                || ["user.name", "user.language"].contains(&key.path.as_str());
            assert_eq!(key.simple, expected, "{}", key.path);
        });
    }
}
