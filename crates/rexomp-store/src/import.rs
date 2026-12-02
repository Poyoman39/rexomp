//! `rexomp import` (§12.6): another tool's state becomes intents. The source is only read.
//! Every intent's id is derived from its source and target, so a second run never queues the
//! same thing twice.

use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use rexomp_domain::ids::OpId;
use rexomp_domain::ops::{ClientInfo, Intent, Op};
use rexomp_domain::state::State;
use sha2::{Digest, Sha256};

use crate::error::Result;
use crate::intents::Intents;
use crate::paths::StateDir;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Outcome {
    Queued,
    /// `--dry-run`: would be queued.
    Planned,
    /// Already in the state or pending: nothing to do.
    Present,
    Skipped(String),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Item {
    pub source: String,
    pub target: String,
    pub outcome: Outcome,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ImportReport {
    pub items: Vec<Item>,
}

struct Planned {
    item: Item,
    intent: Option<Intent>,
}

impl Planned {
    /// Links each planned intent (or only plans it with `dry_run`).
    fn queue(dir: &StateDir, planned: Vec<Planned>, dry_run: bool) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        for Planned { mut item, intent } in planned {
            if let Some(intent) = intent {
                item.outcome = if dry_run {
                    Outcome::Planned
                } else if Intents::link(dir, &intent)? {
                    Outcome::Queued
                } else {
                    Outcome::Present
                };
            }
            items.push(item);
        }
        Ok(items)
    }

    fn memory_file(
        state: &State,
        (source, target): (String, String),
        content: String,
        mtime: u64,
        now: u64,
        client: &ClientInfo,
    ) -> Planned {
        let outcome = match state.memory.get(&target) {
            Some(current) if *current == content => Some(Outcome::Present),
            Some(_) => Some(Outcome::Skipped(format!(
                "{target} exists with other content"
            ))),
            None => None,
        };
        let id = Self::id(mtime, &[&target, &content]);
        let op = Op::MemoryPut {
            path: target.clone(),
            base: None,
            content,
        };
        Self::plan(source, target, outcome, id, now, client, op)
    }

    fn plan(
        source: String,
        target: String,
        outcome: Option<Outcome>,
        id: OpId,
        now: u64,
        client: &ClientInfo,
        op: Op,
    ) -> Planned {
        let intent = outcome.is_none().then(|| Intent {
            id,
            at: now,
            client: client.clone(),
            op,
        });
        Planned {
            item: Item {
                source,
                target,
                outcome: outcome.unwrap_or(Outcome::Planned),
            },
            intent,
        }
    }

    fn skipped(source: String, target: String, reason: String) -> Planned {
        Planned {
            item: Item {
                source,
                target,
                outcome: Outcome::Skipped(reason),
            },
            intent: None,
        }
    }

    /// Same source and target, same id; the time part keeps ids roughly in source order.
    fn id(ms: u64, parts: &[&str]) -> OpId {
        let mut hasher = Sha256::new();
        for part in ["import"].iter().chain(parts) {
            hasher.update(part.as_bytes());
            hasher.update([0]);
        }
        let digest = hasher.finalize();
        let random = digest[..16]
            .iter()
            .fold(0u128, |value, byte| (value << 8) | u128::from(*byte));
        OpId::next(ms, random, None)
    }

    fn mtime(path: &Path) -> u64 {
        fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |elapsed| {
                u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
            })
    }
}

mod rexomp09;
pub use rexomp09::Rexomp09Import;
