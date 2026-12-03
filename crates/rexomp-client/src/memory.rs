//! `rexomp memory` seen from a client (§6.5): reads use the overlay, writes are intents, and a
//! write on a stale base is merged here first, so conflicts reach the agent that can resolve them.

use rexomp_domain::clock::Clock;
use rexomp_domain::ids::OpId;
use rexomp_domain::memory::MemoryKit;
use rexomp_domain::ops::{ClientInfo, Op};
use rexomp_domain::state::Doc;
use rexomp_memory::Kit;
use rexomp_memory::format::Format;
use rexomp_memory::tree::MemoryPath;
use rexomp_store::StoreError;
use rexomp_store::intents::Intents;
use rexomp_store::memory::MemoryFiles;
use rexomp_store::overlay::{Overlay, Snapshot};
use rexomp_store::paths::StateDir;

#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("{0}")]
    Invalid(String),
    #[error("no memory file {0}")]
    Missing(String),
    #[error("{path}: rev {rev} is unknown; run `memory get {path}` again")]
    UnknownBase { path: String, rev: String },
    /// Refusal (exit 2): the file changed since the base and this change cannot be merged.
    #[error("{path} changed since rev {base} (now {current}); get it again")]
    Stale {
        path: String,
        base: String,
        current: String,
    },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum PutOutcome {
    Queued {
        id: OpId,
        rev: String,
        merged: bool,
        warnings: Vec<String>,
    },
    Unchanged {
        rev: String,
    },
    /// Refusal (exit 2): nothing queued; `markers` is the merge with conflict markers.
    Conflict {
        markers: String,
        current: String,
    },
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Listed {
    pub path: String,
    pub rev: String,
    pub chars: usize,
    pub pending: bool,
    pub generated: bool,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Logged {
    pub rev: String,
    /// UTC stamp of a saved version; `None` for the current and pending ones.
    pub stamp: Option<String>,
    pub label: &'static str,
}

pub struct MemoryClient;

impl MemoryClient {
    pub const NONE: &'static str = Kit::REV_NONE;

    /// The current content and its rev, from the overlay; `rev` asks for an older version.
    pub fn get(
        dir: &StateDir,
        path: &str,
        rev: Option<&str>,
    ) -> Result<(String, String), MemoryError> {
        let snapshot = Overlay::read(dir, &Kit)?;
        let content = match rev {
            None => Self::generated(dir, &snapshot, path)
                .or_else(|| snapshot.state.memory.get(path).cloned())
                .ok_or_else(|| MemoryError::Missing(path.to_owned()))?,
            Some(rev) => Self::version(dir, &snapshot, path, rev)?
                .flatten()
                .ok_or_else(|| MemoryError::UnknownBase {
                    path: path.to_owned(),
                    rev: rev.to_owned(),
                })?,
        };
        Ok((Kit.rev(&content), content))
    }

    pub fn put(
        dir: &StateDir,
        clock: &dyn Clock,
        client: ClientInfo,
        path: &str,
        base: &str,
        content: &str,
    ) -> Result<PutOutcome, MemoryError> {
        let kind = MemoryPath::kind(path).map_err(MemoryError::Invalid)?;
        let report = Format::check(kind, content);
        if !report.errors.is_empty() {
            return Err(MemoryError::Invalid(format!(
                "{path}: {}",
                report.errors.join("; ")
            )));
        }
        let snapshot = Overlay::read(dir, &Kit)?;
        let current = snapshot.state.memory.get(path);
        let current_rev = Self::rev_of(current.map(String::as_str));
        if current.map(String::as_str) == Some(content) {
            return Ok(PutOutcome::Unchanged { rev: current_rev });
        }
        let (next, merged) = if base == current_rev {
            (content.to_owned(), false)
        } else {
            let Some(base_content) = Self::version(dir, &snapshot, path, base)? else {
                return Err(MemoryError::UnknownBase {
                    path: path.to_owned(),
                    rev: base.to_owned(),
                });
            };
            let ours = current.map_or("", String::as_str);
            match Kit.merge(base_content.as_deref().unwrap_or(""), ours, content) {
                Ok(merged) => (merged, true),
                Err(markers) => {
                    return Ok(PutOutcome::Conflict {
                        markers,
                        current: current_rev,
                    });
                }
            }
        };
        let op = Op::MemoryPut {
            path: path.to_owned(),
            base: current.cloned(),
            content: next.clone(),
        };
        let intent = Intents::append(dir, clock, client, op)?;
        Ok(PutOutcome::Queued {
            id: intent.id,
            rev: Kit.rev(&next),
            merged,
            warnings: Format::check(kind, &next).warnings,
        })
    }

    pub fn rm(
        dir: &StateDir,
        clock: &dyn Clock,
        client: ClientInfo,
        path: &str,
        base: &str,
    ) -> Result<OpId, MemoryError> {
        MemoryPath::kind(path).map_err(MemoryError::Invalid)?;
        let snapshot = Overlay::read(dir, &Kit)?;
        let current = snapshot
            .state
            .memory
            .get(path)
            .ok_or_else(|| MemoryError::Missing(path.to_owned()))?;
        let current_rev = Kit.rev(current);
        if base != current_rev {
            return Err(MemoryError::Stale {
                path: path.to_owned(),
                base: base.to_owned(),
                current: current_rev,
            });
        }
        let op = Op::MemoryRemoved {
            path: path.to_owned(),
            base: current.clone(),
        };
        Ok(Intents::append(dir, clock, client, op)?.id)
    }

    pub fn mv(
        dir: &StateDir,
        clock: &dyn Clock,
        client: ClientInfo,
        from: &str,
        to: &str,
    ) -> Result<OpId, MemoryError> {
        MemoryPath::kind(from).map_err(MemoryError::Invalid)?;
        MemoryPath::kind(to).map_err(MemoryError::Invalid)?;
        let snapshot = Overlay::read(dir, &Kit)?;
        if !snapshot.state.memory.contains_key(from) {
            return Err(MemoryError::Missing(from.to_owned()));
        }
        if from == to || snapshot.state.memory.contains_key(to) {
            return Err(MemoryError::Invalid(format!("{to} already exists")));
        }
        let op = Op::MemoryMoved {
            from: from.to_owned(),
            to: to.to_owned(),
        };
        Ok(Intents::append(dir, clock, client, op)?.id)
    }

    /// Every file, the generated ones included, with pending changes marked.
    pub fn ls(dir: &StateDir) -> Result<Vec<Listed>, MemoryError> {
        let snapshot = Overlay::read(dir, &Kit)?;
        let mut listed: Vec<Listed> = snapshot
            .state
            .memory
            .iter()
            .map(|(path, content)| Listed {
                path: path.clone(),
                rev: Kit.rev(content),
                chars: content.chars().count(),
                pending: snapshot.committed.memory.get(path) != Some(content),
                generated: false,
            })
            .collect();
        let mut generated = vec![
            MemoryPath::INDEX.to_owned(),
            MemoryPath::IN_FLIGHT.to_owned(),
        ];
        generated.extend(
            snapshot
                .state
                .done
                .keys()
                .map(|week| MemoryPath::done(week)),
        );
        for path in generated {
            if let Some(content) = Self::generated(dir, &snapshot, &path) {
                listed.push(Listed {
                    rev: Kit.rev(&content),
                    chars: content.chars().count(),
                    pending: false,
                    generated: true,
                    path,
                });
            }
        }
        listed.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(listed)
    }

    /// Versions of `path`, newest first: pending, current, then the saved history.
    pub fn log(dir: &StateDir, path: &str) -> Result<Vec<Logged>, MemoryError> {
        let snapshot = Overlay::read(dir, &Kit)?;
        let mut log = Vec::new();
        let overlay = snapshot.state.memory.get(path);
        let committed = snapshot.committed.memory.get(path);
        if let Some(content) = overlay.filter(|_| overlay != committed) {
            log.push(Logged {
                rev: Kit.rev(content),
                stamp: None,
                label: "pending",
            });
        }
        if let Some(content) = committed {
            log.push(Logged {
                rev: Kit.rev(content),
                stamp: None,
                label: if overlay.is_some() {
                    "current"
                } else {
                    "removal pending"
                },
            });
        }
        for version in MemoryFiles::history(dir, path)?.into_iter().rev() {
            log.push(Logged {
                rev: version.rev,
                stamp: Some(version.stamp),
                label: "saved",
            });
        }
        if log.is_empty() {
            return Err(MemoryError::Missing(path.to_owned()));
        }
        Ok(log)
    }

    fn rev_of(content: Option<&str>) -> String {
        content.map_or_else(|| Self::NONE.to_owned(), |content| Kit.rev(content))
    }

    /// A generated file as the core wrote it, or rendered from the overlay while an intent that
    /// changes it is pending or the core has not written it yet.
    fn generated(dir: &StateDir, snapshot: &Snapshot, path: &str) -> Option<String> {
        let week = path
            .strip_prefix(MemoryPath::DONE_DIR)
            .and_then(|rest| rest.strip_prefix('/'))
            .and_then(|rest| rest.strip_suffix(".md"));
        let lines = week.and_then(|week| snapshot.state.done.get(week));
        if path != MemoryPath::INDEX && path != MemoryPath::IN_FLIGHT && lines.is_none() {
            return None;
        }
        let settled = snapshot
            .pending
            .iter()
            .all(|intent| !matches!(intent.op.doc(), Doc::Memory | Doc::RexompTabs));
        if settled && let Ok(content) = std::fs::read_to_string(dir.memory().join(path)) {
            return Some(content);
        }
        Some(match (week, lines) {
            (Some(week), Some(lines)) => Kit.done_week(week, lines),
            _ if path == MemoryPath::INDEX => Kit.index(&snapshot.state),
            _ => Kit.in_flight(&snapshot.state.rexomp_tabs),
        })
    }

    /// The content `path` had at `rev`: `Some(None)` for `none` (absent), `None` if unknown.
    /// Looks at the overlay, the committed state, pending intents and the saved history.
    fn version(
        dir: &StateDir,
        snapshot: &Snapshot,
        path: &str,
        rev: &str,
    ) -> Result<Option<Option<String>>, MemoryError> {
        if rev == Self::NONE {
            return Ok(Some(None));
        }
        let mut candidates: Vec<&String> = Vec::new();
        candidates.extend(snapshot.state.memory.get(path));
        candidates.extend(snapshot.committed.memory.get(path));
        for intent in &snapshot.pending {
            match &intent.op {
                Op::MemoryPut {
                    path: p,
                    base,
                    content,
                } if p == path => {
                    candidates.push(content);
                    candidates.extend(base);
                }
                Op::MemoryRemoved { path: p, base } if p == path => candidates.push(base),
                _ => {}
            }
        }
        if let Some(found) = candidates
            .into_iter()
            .find(|content| Kit.rev(content) == rev)
        {
            return Ok(Some(Some(found.clone())));
        }
        for version in MemoryFiles::history(dir, path)? {
            if version.rev == rev {
                let content =
                    std::fs::read_to_string(&version.file).map_err(|source| StoreError::Io {
                        path: version.file.clone(),
                        source,
                    })?;
                return Ok(Some(Some(content)));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests;
