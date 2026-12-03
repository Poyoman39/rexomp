//! The core's apply loop: the only committer of state (§12.5).
//!
//! Per intent, in id order: skip an id already applied; append the op to the journal (the commit
//! point); write the state file it touched; delete the intent. A crash anywhere is repaired at the
//! next [`Applier::open`]: the journal entries newer than a file are replayed, and an intent whose
//! id is already applied is deleted.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

use rexomp_domain::clock::Clock;
use rexomp_domain::memory::MemoryKit;
use rexomp_domain::ops::{Effect, Op, Reducer};
use rexomp_domain::state::{Doc, RexompTab, RexompTabStatus, State};

use crate::atomic::Atomic;
use crate::clock::Millis;
use crate::error::{At, Result};
use crate::files::{DOCS, StateFiles};
use crate::intents::{IntentFile, Intents, PendingFile, RejectedIntent};
use crate::journal::{AppliedIndex, Entry, Journal};
use crate::memory::{MemoryFiles, Stale};
use crate::migrate::Migrate;
use crate::paths::StateDir;

const ROTATE_AT: u64 = 1024 * 1024;
const STALE_TMP: Duration = Duration::from_secs(3600);
/// Rejected intents kept for `core status`.
const REJECTED_KEPT: usize = if cfg!(test) { 3 } else { 100 };

/// Points between the durable steps of one apply, where a crash is simulated in tests.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Step {
    BeforeJournal,
    AfterJournal,
    BeforeFileRename,
    BeforeUnlink,
    BeforeRejectUnlink,
    BeforeDuplicateUnlink,
    AfterMemoryFile,
}

#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub struct Drained {
    pub changed: usize,
    pub unchanged: usize,
    pub rejected: usize,
    pub duplicates: usize,
    /// State files that changed, for `state.changed` notifications.
    pub docs: Vec<Doc>,
    /// Memory files that changed, for `memory.changed` notifications.
    pub memory: Vec<String>,
    /// Set when draining stopped at an intent this binary cannot read (written by a newer rexomp).
    pub blocked: Option<String>,
}

/// What the writes of one op need from the state before it is reduced in place.
enum Before {
    /// The previous contents of the memory files the op names.
    Memory(Vec<(String, Option<String>)>),
    RexompTabs {
        active: usize,
        in_flight: String,
    },
    Other,
}

impl Before {
    fn of(state: &State, op: &Op, kit: &dyn MemoryKit) -> Before {
        match op.doc() {
            Doc::Memory => Before::Memory(
                op.memory_paths()
                    .into_iter()
                    .map(|path| (path.to_owned(), state.memory.get(path).cloned()))
                    .collect(),
            ),
            Doc::RexompTabs => Before::RexompTabs {
                active: Self::active(&state.rexomp_tabs),
                in_flight: kit.in_flight(&state.rexomp_tabs),
            },
            _ => Before::Other,
        }
    }

    fn active(rexomp_tabs: &[RexompTab]) -> usize {
        rexomp_tabs
            .iter()
            .filter(|tab| tab.status != RexompTabStatus::Wrapped)
            .count()
    }
}

pub struct Applier<'c> {
    dir: StateDir,
    clock: &'c dyn Clock,
    kit: &'c dyn MemoryKit,
    state: State,
    seqs: [u64; DOCS],
    seq: u64,
    applied: AppliedIndex,
    journal: File,
    journal_len: u64,
    rotate_at: u64,
    newer: Vec<Doc>,
    /// Tests only: fail at the n-th checkpoint, simulating a crash there.
    pub(crate) crash_at: Option<usize>,
}

impl<'c> Applier<'c> {
    /// Loads and migrates the state, repairs a torn journal and replays what a crash left out.
    /// On any error from [`Self::drain`], drop the applier and open a new one.
    pub fn open(
        dir: &StateDir,
        clock: &'c dyn Clock,
        kit: &'c dyn MemoryKit,
    ) -> Result<Applier<'c>> {
        dir.create()?;
        let _ = Atomic::sweep(&dir.tmp(), STALE_TMP);
        Migrate::state_dir(dir)?;
        let loaded = StateFiles::load(dir, true)?;
        let mut applied = AppliedIndex::load(&dir.applied_index())?;
        let journal_path = dir.journal();
        let read = Journal::read(&journal_path)?;
        if read.torn {
            tracing::warn!("dropping a torn journal line left by a crash");
            let file = OpenOptions::new()
                .write(true)
                .open(&journal_path)
                .at(&journal_path)?;
            file.set_len(read.valid_len).at(&journal_path)?;
            Atomic::fsync(&file).at(&journal_path)?;
        }
        let mut seq = applied
            .last_seq
            .max(loaded.seqs.into_iter().max().unwrap_or(0));
        for entry in &read.entries {
            applied.insert(entry.intent.id);
            seq = seq.max(entry.seq);
        }
        let mut applier = Applier {
            dir: dir.clone(),
            clock,
            kit,
            seq,
            state: loaded.state,
            seqs: loaded.seqs,
            applied,
            journal: Self::open_journal(&journal_path)?,
            journal_len: read.valid_len,
            rotate_at: ROTATE_AT,
            newer: loaded.newer,
            crash_at: None,
        };
        if applier.newer.is_empty() {
            for entry in read.entries {
                applier.replay(entry)?;
            }
            // Generated files are derived: a crash after a commit leaves them for here.
            MemoryFiles::derive(&applier.dir, &applier.state, kit)?;
        }
        Ok(applier)
    }

    /// The last applied sequence number.
    pub fn seq(&self) -> u64 {
        self.seq
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// Files written by a newer rexomp; while any exists nothing is applied.
    pub fn newer(&self) -> &[Doc] {
        &self.newer
    }

    /// Applies every pending intent in id order, including intents linked late with older ids.
    pub fn drain(&mut self) -> Result<Drained> {
        let mut drained = Drained::default();
        if !self.newer.is_empty() {
            drained.blocked = Some(format!(
                "state written by a newer rexomp ({}); upgrade rexomp to apply intents",
                self.newer
                    .iter()
                    .map(|doc| doc.file_name())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            return Ok(drained);
        }
        loop {
            let pending = Intents::list(&self.dir)?;
            if pending.is_empty() {
                return Ok(drained);
            }
            for file in pending {
                if let Some(reason) = self.apply(&file, &mut drained)? {
                    drained.blocked = Some(reason);
                    return Ok(drained);
                }
            }
        }
    }

    /// Returns a reason when this intent cannot be read by this binary, which stops the drain so
    /// later intents never apply before it.
    fn apply(&mut self, file: &PendingFile, drained: &mut Drained) -> Result<Option<String>> {
        let intent = match Intents::read(file)? {
            None => return Ok(None),
            Some(IntentFile::Intent(intent)) => *intent,
            Some(IntentFile::Unknown { error, .. }) => {
                return Ok(Some(format!(
                    "intent {} needs a newer rexomp: {error}",
                    file.id
                )));
            }
            Some(IntentFile::Corrupt { error }) => {
                let raw = fs::read_to_string(&file.path).unwrap_or_default();
                self.reject(
                    file,
                    serde_json::Value::String(raw),
                    format!("unreadable intent: {error}"),
                )?;
                drained.rejected += 1;
                return Ok(None);
            }
        };
        if self.applied.contains(intent.id) {
            self.checkpoint(Step::BeforeDuplicateUnlink)?;
            Self::unlink(file)?;
            drained.duplicates += 1;
            return Ok(None);
        }
        let before = Before::of(&self.state, &intent.op, self.kit);
        // A rejection leaves the state untouched; after any later error the applier is dropped.
        let effect = match Reducer::reduce(&mut self.state, &intent, self.kit) {
            Ok(effect) => effect,
            Err(rejection) => {
                tracing::warn!(id = %intent.id, op = intent.op.name(), "rejected: {rejection}");
                if let Some(conflict) = &rejection.conflict {
                    MemoryFiles::keep_conflict(&self.dir, intent.id, conflict)?;
                }
                let value = serde_json::to_value(&intent).at(&file.path)?;
                self.reject(file, value, rejection.reason)?;
                drained.rejected += 1;
                return Ok(None);
            }
        };
        self.checkpoint(Step::BeforeJournal)?;
        let seq = self.seq + 1;
        self.append(&Entry {
            seq,
            changed: effect == Effect::Changed,
            intent: intent.clone(),
        })?;
        self.seq = seq;
        self.applied.insert(intent.id);
        self.checkpoint(Step::AfterJournal)?;
        if effect == Effect::Changed {
            self.write(&intent.op, &before, seq)?;
            drained.changed += 1;
            if !drained.docs.contains(&intent.op.doc()) {
                drained.docs.push(intent.op.doc());
            }
            for path in intent.op.memory_paths() {
                if !drained.memory.iter().any(|known| known == path) {
                    drained.memory.push(path.to_owned());
                }
            }
        } else {
            drained.unchanged += 1;
        }
        self.checkpoint(Step::BeforeUnlink)?;
        Self::unlink(file)?;
        tracing::debug!(id = %intent.id, op = intent.op.name(), seq, "applied");
        if self.journal_len >= self.rotate_at {
            self.rotate()?;
        }
        Ok(None)
    }

    /// Re-applies a changing journal entry newer than its file (a crash between journal and file).
    fn replay(&mut self, entry: Entry) -> Result<()> {
        let doc = entry.intent.op.doc();
        if !entry.changed || self.seqs[doc.index()] >= entry.seq {
            return Ok(());
        }
        tracing::info!(id = %entry.intent.id, seq = entry.seq, "replaying from the journal");
        let before = Before::of(&self.state, &entry.intent.op, self.kit);
        // Unchanged here means its markdown was already written before the crash.
        let _ = Reducer::reduce(&mut self.state, &entry.intent, self.kit);
        self.write(&entry.intent.op, &before, entry.seq)
    }

    fn append(&mut self, entry: &Entry) -> Result<()> {
        let path = self.dir.journal();
        let line = Journal::encode(entry).at(&path)?;
        self.journal.write_all(&line).at(&path)?;
        Atomic::fsync(&self.journal).at(&path)?;
        self.journal_len += line.len() as u64;
        Ok(())
    }

    fn write(&mut self, op: &Op, before: &Before, seq: u64) -> Result<()> {
        let doc = op.doc();
        if let Before::Memory(old) = before {
            let crash_at = &mut self.crash_at;
            let mut checkpoint = || Self::tick(crash_at, Step::AfterMemoryFile);
            MemoryFiles::project(
                &self.dir,
                old,
                &self.state,
                self.kit,
                self.clock,
                &mut checkpoint,
            )?;
        }
        let path = self.dir.doc(doc);
        let bytes = StateFiles::encode(doc, &self.state, seq).at(&path)?;
        let tmp = Atomic::stage(&self.dir.tmp(), &bytes).at(&path)?;
        self.checkpoint(Step::BeforeFileRename)?;
        Atomic::commit(&tmp, &path).at(&path)?;
        self.seqs[doc.index()] = seq;
        let stale = match before {
            Before::Memory(_) => Stale {
                index: true,
                in_flight: false,
                weeks: match op {
                    Op::DoneLogged { week, .. } => vec![week.as_str()],
                    _ => Vec::new(),
                },
            },
            Before::RexompTabs { active, in_flight } => Stale {
                index: *active != Before::active(&self.state.rexomp_tabs),
                in_flight: *in_flight != self.kit.in_flight(&self.state.rexomp_tabs),
                weeks: Vec::new(),
            },
            Before::Other => return Ok(()),
        };
        MemoryFiles::refresh(&self.dir, &self.state, self.kit, &stale)
    }

    fn reject(
        &mut self,
        file: &PendingFile,
        intent: serde_json::Value,
        reason: String,
    ) -> Result<()> {
        let record = RejectedIntent {
            reason,
            rejected_at: self.clock.millis(),
            intent,
        };
        let path = self.dir.rejected().join(format!("{}.json", file.id));
        let bytes = serde_json::to_vec_pretty(&record).at(&path)?;
        match Atomic::create_new(&self.dir.tmp(), &path, &bytes) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            other => other.at(&path)?,
        }
        if let Err(error) = Intents::prune_rejected(&self.dir, REJECTED_KEPT) {
            tracing::warn!("pruning rejected intents: {error}");
        }
        self.checkpoint(Step::BeforeRejectUnlink)?;
        Self::unlink(file)
    }

    /// Saves the index with every id first, so rotating never forgets an applied id.
    fn rotate(&mut self) -> Result<()> {
        self.applied.last_seq = self.seq;
        self.applied
            .save(&self.dir.tmp(), &self.dir.applied_index())?;
        let (journal, rotated) = (self.dir.journal(), self.dir.journal_rotated());
        fs::rename(&journal, &rotated).at(&journal)?;
        self.journal = Self::open_journal(&journal)?;
        self.journal_len = 0;
        Ok(())
    }

    fn open_journal(path: &Path) -> Result<File> {
        OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)
            .at(path)
    }

    fn unlink(file: &PendingFile) -> Result<()> {
        match fs::remove_file(&file.path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other.at(&file.path),
        }
    }

    fn checkpoint(&mut self, step: Step) -> Result<()> {
        Self::tick(&mut self.crash_at, step)
    }

    fn tick(crash_at: &mut Option<usize>, step: Step) -> Result<()> {
        if let Some(countdown) = crash_at.as_mut() {
            if *countdown == 0 {
                *crash_at = None;
                return Err(crate::error::StoreError::Io {
                    path: std::path::PathBuf::new(),
                    source: io::Error::other(format!("simulated crash at {step:?}")),
                });
            }
            *countdown -= 1;
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn set_rotate_at(&mut self, bytes: u64) {
        self.rotate_at = bytes;
    }
}

#[cfg(test)]
mod tests;
