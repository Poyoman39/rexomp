//! Read-your-writes reads: the state files plus every pending intent, folded through the same
//! reducer as the core (§5.1, §12.5). No lock: a read that raced a commit is simply read again.

use rexomp_domain::memory::MemoryKit;
use rexomp_domain::ops::{Intent, Reducer};
use rexomp_domain::state::State;

use crate::error::Result;
use crate::files::StateFiles;
use crate::intents::{IntentFile, Intents};
use crate::paths::StateDir;

const ATTEMPTS: usize = 3;

#[derive(Clone, Debug)]
pub struct Snapshot {
    /// What the core has committed.
    pub committed: State,
    /// `committed` plus the pending intents: what every client should show and check.
    pub state: State,
    pub pending: Vec<Intent>,
    /// Pending intents written by a newer rexomp, which this binary cannot fold.
    pub unknown: usize,
}

pub struct Overlay;

impl Overlay {
    pub fn read(dir: &StateDir, kit: &dyn MemoryKit) -> Result<Snapshot> {
        Self::read_with(dir, kit, || {})
    }

    /// [`Self::read`] without the memory tree: `memory` stays empty in both states.
    pub fn read_state(dir: &StateDir, kit: &dyn MemoryKit) -> Result<Snapshot> {
        Self::fold(dir, kit, false, || {})
    }

    /// `between` runs after the files are read and before the intents are listed, where a commit
    /// by the core would otherwise make the read miss an op.
    pub(crate) fn read_with(
        dir: &StateDir,
        kit: &dyn MemoryKit,
        between: impl FnMut(),
    ) -> Result<Snapshot> {
        Self::fold(dir, kit, true, between)
    }

    fn fold(
        dir: &StateDir,
        kit: &dyn MemoryKit,
        memory: bool,
        mut between: impl FnMut(),
    ) -> Result<Snapshot> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let loaded = if memory {
                StateFiles::load(dir, false)?
            } else {
                StateFiles::load_state(dir, false)?
            };
            between();
            let mut snapshot = Snapshot {
                state: loaded.state.clone(),
                committed: loaded.state,
                pending: Vec::new(),
                unknown: 0,
            };
            for file in Intents::list(dir)? {
                match Intents::read(&file)? {
                    Some(IntentFile::Intent(intent)) => snapshot.pending.push(*intent),
                    Some(IntentFile::Unknown { .. }) => snapshot.unknown += 1,
                    Some(IntentFile::Corrupt { .. }) | None => {}
                }
            }
            // Folding an intent the core applied meanwhile is harmless (idempotent ops); only a
            // file that changed between the read and the listing can hide an op.
            if loaded.stamps == StateFiles::stamps(dir) || attempt == ATTEMPTS {
                Reducer::fold(&mut snapshot.state, &snapshot.pending, kit);
                if !memory {
                    // Pending memory writes folded into an empty tree are partial: drop them.
                    snapshot.state.memory.clear();
                }
                return Ok(snapshot);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rexomp_domain::ops::{ClientInfo, ClientKind, Op};
    use rexomp_domain::state::{Doc, State};
    use rexomp_memory::Kit;

    use super::Overlay;
    use crate::clock::FixedClock;
    use crate::files::StateFiles;
    use crate::intents::Intents;
    use crate::paths::StateDir;

    #[test]
    fn a_state_read_is_the_full_read_without_the_memory_tree() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        let mut committed = State::default();
        committed.debug_notes.insert("k".to_owned(), "v".to_owned());
        committed
            .done
            .entry("2026-W01".to_owned())
            .or_default()
            .insert("s".to_owned(), "- s".to_owned());
        for doc in Doc::ALL {
            fs::write(
                dir.doc(doc),
                StateFiles::encode(doc, &committed, 1).unwrap(),
            )
            .unwrap();
        }
        fs::create_dir_all(dir.memory()).unwrap();
        fs::write(dir.memory().join("decisions.md"), "# Decisions\n").unwrap();
        let client = ClientInfo {
            kind: ClientKind::Cli,
            pid: 7,
            role: None,
            block: None,
        };
        let clock = FixedClock(1_000);
        let ops = [
            Op::DebugNoteSet {
                key: "p".to_owned(),
                text: "pending".to_owned(),
            },
            Op::MemoryPut {
                path: "decisions.md".to_owned(),
                base: Some("# Decisions\n".to_owned()),
                content: "# Decisions\n\nmore\n".to_owned(),
            },
        ];
        for op in ops {
            Intents::append(&dir, &clock, client.clone(), op).unwrap();
        }

        let full = Overlay::read(&dir, &Kit).unwrap();
        let lean = Overlay::read_state(&dir, &Kit).unwrap();

        assert!(!full.state.memory.is_empty());
        assert!(lean.state.memory.is_empty() && lean.committed.memory.is_empty());
        assert_eq!(lean.pending, full.pending);
        let without_memory = |state: &State| State {
            memory: Default::default(),
            ..state.clone()
        };
        assert_eq!(lean.state, without_memory(&full.state));
        assert_eq!(lean.committed, without_memory(&full.committed));
        assert_eq!(lean.state.debug_notes["p"], "pending");
    }
}
