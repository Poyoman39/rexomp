//! What the reducer and the store need from the memory tree (§6), implemented by `rexomp-memory`.

use std::collections::BTreeMap;

use crate::state::{RexompTab, State};

/// Memory rules that are pure but live in `rexomp-memory` (§11): merge, revisions and the files
/// the core generates.
pub trait MemoryKit {
    /// Line-based 3-way merge. `Err` holds the text with conflict markers.
    fn merge(&self, base: &str, ours: &str, theirs: &str) -> Result<String, String>;

    /// Short content revision shown to agents (`rev: <sha8>`).
    fn rev(&self, content: &str) -> String;

    /// `README.md`: every file, one line each, in sections mirroring the tree.
    fn index(&self, state: &State) -> String;

    /// `work/in-flight.md`: one line per active rexompTab.
    fn in_flight(&self, rexomp_tabs: &[RexompTab]) -> String;

    /// `work/done/<week>.md`: one line per wrap, by slug.
    fn done_week(&self, week: &str, lines: &BTreeMap<String, String>) -> String;
}

/// A queued memory write that could not be merged at apply time. The core keeps the current file,
/// saves this version under `.conflicts/` and asks a master to reconcile (§6.5).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MemoryConflict {
    pub path: String,
    pub content: String,
}
