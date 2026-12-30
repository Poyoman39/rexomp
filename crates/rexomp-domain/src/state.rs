//! Project state as committed by the core and folded by every reader (§12.5). Times are Unix ms.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ids::OpId;
use crate::ports::WorktreeEntry;
use crate::wrap::{WrapResult, WrapStep};

/// Everything the reducer may change. Each field is one state file ([`Doc`]).
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct State {
    pub project: Option<Project>,
    pub masters: Vec<Master>,
    pub rexomp_tabs: Vec<RexompTab>,
    pub panes: Vec<Pane>,
    pub debug_notes: BTreeMap<String, String>,
    /// Memory tree (§6): path relative to `memory/` → markdown, without the generated files.
    pub memory: BTreeMap<String, String>,
    /// Done log (§6.1): ISO week → slug → line.
    pub done: BTreeMap<String, BTreeMap<String, String>>,
    pub subs: BTreeMap<String, Sub>,
    pub side_agents: Vec<SideAgent>,
}

impl State {
    /// The side agent whose pane is `block`.
    pub fn side_agent_in(&self, block: &str) -> Option<&SideAgent> {
        self.side_agents.iter().find(|agent| agent.block == block)
    }

    pub fn session_started_at(&self) -> u64 {
        self.masters
            .iter()
            .map(|master| master.started_at)
            .max()
            .unwrap_or(0)
    }

    /// The rexompTabs whose parent is `slug`, wrapped ones included.
    pub fn children<'a>(&'a self, slug: &'a str) -> impl Iterator<Item = &'a RexompTab> {
        self.rexomp_tabs
            .iter()
            .filter(move |tab| tab.parent.as_deref() == Some(slug))
    }

    /// The children of `slug` not wrapped yet.
    pub fn active_children<'a>(&'a self, slug: &'a str) -> impl Iterator<Item = &'a RexompTab> {
        self.children(slug)
            .filter(|tab| tab.status != RexompTabStatus::Wrapped)
    }

    /// The subs `block` started that did not end yet.
    pub fn running_subs<'a>(&'a self, block: &'a str) -> impl Iterator<Item = &'a Sub> {
        self.subs
            .values()
            .filter(move |sub| sub.caller.block == block && sub.status.is_running())
    }

    /// Those the rexompTab `slug` started, from whichever block it had.
    pub fn running_subs_of_tab<'a>(&'a self, slug: &'a str) -> impl Iterator<Item = &'a Sub> {
        self.subs
            .values()
            .filter(move |sub| sub.caller.slug.as_deref() == Some(slug) && sub.status.is_running())
    }
}

/// One state file. Every op touches exactly one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Doc {
    Project,
    Masters,
    RexompTabs,
    Panes,
    DebugNotes,
    /// `memory.json` (seq and done log) plus the markdown tree under `memory/`.
    Memory,
    Subs,
    SideAgents,
}

impl Doc {
    pub const ALL: [Doc; 8] = [
        Doc::Project,
        Doc::Masters,
        Doc::RexompTabs,
        Doc::Panes,
        Doc::DebugNotes,
        Doc::Memory,
        Doc::Subs,
        Doc::SideAgents,
    ];

    pub fn file_name(self) -> &'static str {
        match self {
            Doc::Project => "project.json",
            Doc::Masters => "masters.json",
            Doc::RexompTabs => "rexomp-tabs.json",
            Doc::Panes => "panes.json",
            Doc::DebugNotes => "debug-notes.json",
            Doc::Memory => "memory.json",
            Doc::Subs => "subs.json",
            Doc::SideAgents => "side-agents.json",
        }
    }

    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub root: String,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_from: Option<String>,
}

/// What the config gave an agent when it was first started, for what no flag named: the agent keeps
/// it when it is reopened. A missing field was left to the agent's own default.
#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct AgentDefaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Master {
    pub id: String,
    pub block: String,
    pub rex_session: String,
    pub window: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// When the process `pid` started, as [`AgentProcess::started`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid_started: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "omp_session_file"
    )]
    pub session_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The `--model` it was started with, kept when it is resumed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The `--effort`, likewise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// `None` before rexomp 1.63.0: a resume follows the config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defaults: Option<AgentDefaults>,
    pub started_at: u64,
    pub last_active_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dashboard_block: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RexompTabStatus {
    Active,
    Wrapping,
    Wrapped,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Link {
    pub source: String,
    pub id: String,
    pub url: String,
    pub title: String,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct RexompTab {
    pub slug: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub branch: String,
    pub base: String,
    pub worktree: String,
    pub location_policy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rex_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
    pub status: RexompTabStatus,
    /// The last `--model` it was given, at spawn or respawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The last `--effort`, likewise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// `None` before rexomp 1.63.0: a respawn follows the config.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defaults: Option<AgentDefaults>,
    #[serde(default)]
    pub prepared: bool,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "omp_session_file"
    )]
    pub session_file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// `None` before rexomp recorded it, and while its pane starts: not known to have ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_process: Option<AgentProcess>,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrapped_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<WrapResult>,
    /// The `RexompTabSpawned` op that created this entry, so folding that op again is a no-op.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawned_by: Option<OpId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrap: Option<WrapProgress>,
    /// The local branch existed before spawn (a reused branch): wrap keeps it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub branch_preexisting: bool,
    /// The rexompTab that spawned this one; `None` for a tab spawned by the master.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<TabPr>,
    /// Spawned with `spawn.worktree = false`: no worktree, branch or PR; it works in the main checkout.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_place: bool,
}

/// A process: its pid, and when it started, since a later one may get the same pid. `started` is in
/// the system's own unit, and missing when the system did not say.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct AgentProcess {
    pub pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<u64>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct TabPr {
    pub number: u64,
    pub url: String,
}

impl RexompTab {
    pub const TAB_CLOSED: &str = "closed";

    pub fn tab_closed(&self) -> bool {
        self.tab.as_deref() == Some(Self::TAB_CLOSED)
    }

    pub fn current_branch<'a>(&'a self, worktrees: &'a [WorktreeEntry]) -> &'a str {
        worktrees
            .iter()
            .find(|entry| !entry.prunable && entry.path == Path::new(&self.worktree))
            .and_then(|entry| entry.branch.as_deref())
            .unwrap_or(&self.branch)
    }
}

/// A wrap in progress (§8): its result, and the steps done after the point of no return.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct WrapProgress {
    pub result: WrapResult,
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub committed_at: Option<u64>,
    #[serde(default)]
    pub steps_done: Vec<WrapStep>,
}

/// Who started a sub, as recorded when it did.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct SubCaller {
    pub block: String,
    pub role: String,
    /// Its rexompTab, for a caller that is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubStatus {
    Starting,
    Working,
    Blocked,
    Done,
    Failed,
    Stopped,
}

impl SubStatus {
    pub fn is_running(self) -> bool {
        matches!(
            self,
            SubStatus::Starting | SubStatus::Working | SubStatus::Blocked
        )
    }
}

/// A subagent: an agent of any harness in a detached Rex block, whose end is pinged to its caller.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Sub {
    pub id: String,
    /// Its definition's.
    pub name: String,
    /// What this one does, on one line; `None` in a record older than titles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub caller: SubCaller,
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    pub write: bool,
    pub cwd: String,
    /// The Rex session of its block: its caller's.
    pub rex_session: String,
    /// `None` before its block is open and once it is closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<String>,
    pub status: SubStatus,
    /// The harness's own session id, when it reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    pub started_at: u64,
    /// Set by the reducer when a message puts a finished sub back to work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
    /// Its last answer, relative to the state dir.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

impl Sub {
    /// Running subs one caller may have.
    pub const MAX_RUNNING: usize = 5;

    /// How messages name it: `task "Fix parser tests" (k3x)`.
    pub fn label(&self) -> String {
        let title = self
            .title
            .as_ref()
            .map(|title| format!(" \"{}\"", title.replace('"', "'")))
            .unwrap_or_default();
        format!("{}{title} ({})", self.name, self.id)
    }

    /// When the work it does, or did last, started.
    pub fn turn_started_at(&self) -> u64 {
        self.resumed_at.unwrap_or(self.started_at)
    }
}

/// An ask, dashboard, trigger or setup agent, recorded while it runs so that it comes back after
/// a restart of Rex.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct SideAgent {
    /// Its request: `asks/<id>.md`.
    pub id: String,
    pub role: String,
    pub block: String,
    /// Its row when it opened beside another agent; `None` for one in a tab of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<Pane>,
    pub cwd: String,
    /// The trigger that started it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    /// Its tab closes once it applied its dashboard changes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub close_on_apply: bool,
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defaults: Option<AgentDefaults>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_file: Option<String>,
    pub process: AgentProcess,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Column {
    L,
    R,
    /// The anchor's own column: above the anchor in `column`, below it in `top`.
    Stack,
    Command,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneKind {
    Agent,
    Service,
    /// `/rx-ask`, `/rx-config` and `/rx-dashboard` agents.
    Ask,
    Onboarding,
    Init,
    Band,
    /// The one list of an agent's subagents.
    Panel,
    /// A sub's own block, while it shows beside its caller.
    Sub,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaneState {
    Running,
    Idle,
    Closing,
}

/// A pane row, data only in this phase; the layout engine owns its meaning (§13).
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Pane {
    pub pane_id: String,
    pub block: String,
    pub anchor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub col: Option<Column>,
    pub kind: PaneKind,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    pub state: PaneState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_pgid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_pid: Option<u32>,
    pub created_at: u64,
}
