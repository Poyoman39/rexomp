//! Ports to git, gh and Rex (§11): what the use cases need, as data and traits. The adapter
//! crates implement them over the real CLIs with deadlines; tests implement them with fakes.
//!
//! The traits are synchronous: every adapter call already has a deadline (§12.1), and the
//! one-shot CLI has no runtime to run futures on.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::checks::Checks;
use crate::layout::{Dir, Place, RexView};

/// Why a port call failed. The message is user-facing (`rexomp: <msg>`).
#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
pub enum PortError {
    #[error("{cmd} did not answer within {after_ms} ms")]
    Timeout { cmd: String, after_ms: u64 },
    #[error("{cmd} failed ({code}): {stderr}")]
    Failed {
        cmd: String,
        code: i32,
        stderr: String,
    },
    #[error("{cmd}: {reason}")]
    Unavailable { cmd: String, reason: String },
    #[error("{cmd}: unexpected output: {reason}")]
    Parse { cmd: String, reason: String },
    #[error("{0}")]
    Refused(String),
    #[error("Rex remote control is off: can't focus the tab")]
    RemoteControlOff,
}

pub type PortResult<T> = Result<T, PortError>;

// ---- git

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WorktreeEntry {
    pub path: PathBuf,
    /// `None` when detached.
    pub branch: Option<String>,
    pub head: Option<String>,
    pub bare: bool,
    /// Registered but its directory is gone (`prunable`).
    pub prunable: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Change {
    /// Porcelain v2 `XY`: index then worktree, `.` for unchanged.
    pub code: [char; 2],
    pub path: String,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Status {
    /// `None` when detached.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changes: Vec<Change>,
    pub untracked: Vec<String>,
    pub conflicted: Vec<String>,
}

impl Status {
    pub fn clean(&self) -> bool {
        self.changes.is_empty() && self.untracked.is_empty() && self.conflicted.is_empty()
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FetchOutcome {
    Fetched,
    /// Deadline or network failure: callers continue from the cached ref (§7.4).
    Stale,
}

/// How a worktree's branch starts.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum WorktreeStart {
    /// A new branch from `base`, not tracking it: `--no-track -b <branch> <path> <base>`.
    New { base: String },
    /// The existing local branch, as is: `<path> <branch>`.
    Existing,
    /// A new local branch tracking `origin/<branch>` (a colleague's branch): `--track -b`.
    Tracking,
}

pub trait Git {
    /// Every worktree of the repository holding `repo`, the main checkout first.
    fn worktrees(&self, repo: &Path) -> PortResult<Vec<WorktreeEntry>>;
    /// `git worktree add --quiet …` on `branch`, started as `start` says.
    fn worktree_add(
        &self,
        repo: &Path,
        path: &Path,
        branch: &str,
        start: &WorktreeStart,
    ) -> PortResult<()>;
    fn worktree_add_detached(&self, repo: &Path, path: &Path, rev: &str) -> PortResult<()>;
    fn worktree_move(&self, repo: &Path, from: &Path, to: &Path) -> PortResult<()>;
    fn switch_new(&self, worktree: &Path, branch: &str, base: &str) -> PortResult<()>;
    fn worktree_prune(&self, repo: &Path) -> PortResult<()>;
    fn branch_exists(&self, repo: &Path, branch: &str) -> PortResult<bool>;
    /// `git branch -D <branch>`.
    fn branch_delete(&self, repo: &Path, branch: &str) -> PortResult<()>;
    /// `git check-ref-format --branch`; `Ok(false)` for a bad name.
    fn branch_name_valid(&self, repo: &Path, branch: &str) -> PortResult<bool>;
    fn status(&self, worktree: &Path) -> PortResult<Status>;
    /// One-line commits of `rev` on no remote, or after `base` when the repo has no remote (§8.2).
    fn unpushed(&self, repo: &Path, rev: &str, base: Option<&str>) -> PortResult<Vec<String>>;
    /// `git fetch origin [<refspec>]` under the interactive or background deadline; an empty
    /// refspec fetches everything.
    fn fetch(&self, repo: &Path, refspec: &str, background: bool) -> FetchOutcome;
    /// The commit `rev` names; `None` when it names none.
    fn rev(&self, repo: &Path, rev: &str) -> PortResult<Option<String>>;
    /// `git merge --ff-only <rev>`; fails when it is not a fast-forward.
    fn fast_forward(&self, repo: &Path, rev: &str) -> PortResult<()>;
    /// `origin/HEAD`, then `origin/main`, `origin/master`, else the main checkout's branch (§7.4).
    fn default_base(&self, repo: &Path) -> PortResult<String>;
    /// `git config --get-regexp <pattern>`: `(key, value)` pairs, keys lower-cased by git.
    fn config_regexp(&self, repo: &Path, pattern: &str) -> PortResult<Vec<(String, String)>>;
}

// ---- gh

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum PrState {
    Open,
    Closed,
    Merged,
}

impl PrState {
    pub fn as_str(self) -> &'static str {
        match self {
            PrState::Open => "OPEN",
            PrState::Closed => "CLOSED",
            PrState::Merged => "MERGED",
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Pr {
    pub number: u64,
    pub state: PrState,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default, rename = "headRefOid")]
    pub head: String,
    #[serde(default, rename = "isDraft")]
    pub is_draft: bool,
    #[serde(default, rename = "reviewDecision")]
    pub review_decision: String,
    #[serde(default, rename = "updatedAt")]
    pub updated_at: String,
    #[serde(default)]
    pub checks: Checks,
}

impl Pr {
    pub fn label(&self) -> String {
        format!("#{} {}", self.number, self.state.as_str())
    }
}

pub trait Gh {
    /// The latest PR whose head is `branch`, any state (§8.2 step 4). Always by branch name,
    /// never `HEAD`, so a wrap from the main checkout asks about the rexompTab's branch.
    fn pr_for_branch(&self, repo: &Path, branch: &str) -> PortResult<Option<Pr>>;
    fn prs_by_branch(&self, repo: &Path, branches: &[&str]) -> PortResult<BTreeMap<String, Pr>>;
}

// ---- Rex

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Block {
    pub block_id: String,
    pub window_id: String,
    pub label: String,
}

/// Where a block lives (`rex block inspect`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct BlockPlace {
    pub session_id: String,
    pub block: Block,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct WindowInfo {
    pub window_id: String,
    pub label: String,
    pub blocks: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SessionInfo {
    pub session_id: String,
    pub label: String,
    pub active_window_id: Option<String>,
    pub windows: Vec<WindowInfo>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Created {
    pub window_id: Option<String>,
    pub block_ids: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BlockSize {
    pub columns: u16,
    pub rows: u16,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Right,
    Left,
    Above,
    Below,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Side::Right => "right",
            Side::Left => "left",
            Side::Above => "above",
            Side::Below => "below",
        }
    }
}

/// A new terminal: label, working directory, command and whether it takes focus.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Terminal {
    pub label: String,
    pub cwd: PathBuf,
    pub argv: Vec<String>,
    pub focus: bool,
}

/// A connected Rex app (not a CLI client), which can be told to show a session.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AppClient {
    pub client_id: String,
    pub label: String,
}

pub trait Rex {
    fn block_inspect(&self, block: &str) -> PortResult<BlockPlace>;
    fn session_inspect(&self, session: &str) -> PortResult<SessionInfo>;
    fn session_rename(&self, session: &str, label: &str) -> PortResult<()>;
    fn block_ls(&self, session: &str) -> PortResult<Vec<Block>>;
    fn window_new(&self, session: &str, terminal: &Terminal) -> PortResult<Created>;
    fn window_rename(&self, session: &str, window: &str, label: &str) -> PortResult<()>;
    fn window_move_after(&self, session: &str, window: &str, after: &str) -> PortResult<()>;
    fn window_close(&self, session: &str, window: &str) -> PortResult<()>;
    fn split(
        &self,
        session: &str,
        anchor: &str,
        side: Side,
        ratio: u8,
        terminal: &Terminal,
    ) -> PortResult<String>;
    /// `session.view`: the session's windows and their layouts.
    fn session_view(&self, session: &str) -> PortResult<RexView>;
    /// `session.new_split` beside the split or block `anchor`; returns the new block.
    fn new_split(
        &self,
        session: &str,
        anchor: &str,
        dir: Dir,
        side: Place,
        ratio: Option<f64>,
        terminal: &Terminal,
    ) -> PortResult<String>;
    /// `session.resize_pane`; `ratio` is the before part's fraction.
    fn resize_pane(
        &self,
        session: &str,
        before: &str,
        after: &str,
        dir: Dir,
        ratio: f64,
    ) -> PortResult<()>;
    /// Runs `argv` in a block no window shows, labelled `name`; returns the block. It closes when
    /// the program exits.
    fn block_new_detached(
        &self,
        session: &str,
        cwd: &Path,
        argv: &[String],
        env: &[(String, String)],
        name: &str,
    ) -> PortResult<String>;
    /// Puts `block`, detached or in any window, in a new split on that side of `beside`.
    fn block_move(&self, block: &str, beside: &str, direction: Side) -> PortResult<()>;
    /// Puts `block` alone in a new tab named after it; returns the window.
    fn block_to_tab(&self, block: &str) -> PortResult<String>;
    /// Takes `block` out of its window; its program keeps running.
    fn block_detach(&self, block: &str) -> PortResult<()>;
    fn block_rename(&self, block: &str, label: &str) -> PortResult<()>;
    fn block_close(&self, block: &str) -> PortResult<()>;
    fn block_zoom(&self, block: &str) -> PortResult<()>;
    fn block_send(&self, block: &str, text: &str, submit: Option<&str>) -> PortResult<()>;
    fn block_size(&self, block: &str) -> PortResult<BlockSize>;
    /// The name of the program that has the terminal of `block`, such as `zsh` at its prompt.
    fn block_foreground(&self, block: &str) -> PortResult<String>;
    fn apps(&self) -> PortResult<Vec<AppClient>>;
    /// Show `window` of `session` in the app `client` (`do session.select`).
    fn select(&self, client: &str, session: &str, window: &str) -> PortResult<()>;
}
