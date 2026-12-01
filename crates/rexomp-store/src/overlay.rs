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

    /// `between` runs after the files are read and before the intents are listed, where a commit
    /// by the core would otherwise make the read miss an op.
    pub(crate) fn read_with(
        dir: &StateDir,
        kit: &dyn MemoryKit,
        mut between: impl FnMut(),
    ) -> Result<Snapshot> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let loaded = StateFiles::load(dir, false)?;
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
                return Ok(snapshot);
            }
        }
    }
}
