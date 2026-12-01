//! Ops, the intents that carry them, and the pure reducer shared by the core and every overlay read (§12.5).
//!
//! Every op sets keyed fields to absolute values, so applying it twice gives the same state, and
//! folding an op the core already applied is harmless.

use serde::{Deserialize, Serialize};

use crate::ids::OpId;
use crate::memory::{MemoryConflict, MemoryKit};
use crate::state::{
    Doc, Master, Pane, PaneState, Project, State, Worker, WorkerStatus, WrapProgress,
};
use crate::wrap::{WrapResult, WrapStep};

/// One intent file: `intents/<id>.json`.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Intent {
    pub id: OpId,
    pub at: u64,
    pub client: ClientInfo,
    pub op: Op,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct ClientInfo {
    pub kind: ClientKind,
    pub pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientKind {
    Cli,
    Tui,
    Ext,
    Pane,
    Plugin,
}

/// A state change describing an effect that already happened; never a request for one.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Op {
    ProjectCreated {
        project: Project,
    },
    MasterStarted {
        master: Master,
    },
    MasterActive {
        id: String,
        at: u64,
    },
    MasterEnded {
        id: String,
    },
    WorkerSpawned {
        worker: Box<Worker>,
    },
    WorkerTab {
        slug: String,
        rex_session: String,
        block: String,
        window: String,
        tab: String,
    },
    WorkerRenamed {
        slug: String,
        kind: String,
        title: String,
    },
    /// Rex closed the worker's tab (seen by the core's `rex events`).
    WorkerTabClosed {
        slug: String,
        block: String,
    },
    /// The worker's omp transcript, for respawn (pushed by the extension).
    WorkerTranscript {
        slug: String,
        file: String,
    },
    /// Before the point of no return: stores the result for a resumed run.
    WrapStarted {
        slug: String,
        result: WrapResult,
        at: u64,
    },
    /// The worktree is removed: from here the wrap only goes forward.
    WrapCommitted {
        slug: String,
        result: WrapResult,
        at: u64,
    },
    WrapStepDone {
        slug: String,
        step: WrapStep,
    },
    WorkerWrapped {
        slug: String,
        result: WrapResult,
        at: u64,
    },
    PaneOpened {
        pane: Pane,
    },
    PaneStateSet {
        pane_id: String,
        state: PaneState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        done_at: Option<u64>,
    },
    PaneClosed {
        pane_id: String,
    },
    /// Debug only: a harmless keyed note to watch intents flow (`rexomp-next debug note`).
    DebugNoteSet {
        key: String,
        text: String,
    },
    DebugNoteRemoved {
        key: String,
    },
    /// Writes a memory file. `base` is the content the writer started from (`None`: the file did
    /// not exist); when the file moved on since, the core merges again (§6.5).
    MemoryPut {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
        content: String,
    },
    MemoryRemoved {
        path: String,
        base: String,
    },
    MemoryMoved {
        from: String,
        to: String,
    },
    /// One line of the weekly done log, written at wrap commit.
    DoneLogged {
        week: String,
        slug: String,
        line: String,
    },
}

impl Op {
    /// The only state file this op may change.
    pub fn doc(&self) -> Doc {
        match self {
            Op::ProjectCreated { .. } => Doc::Project,
            Op::MasterStarted { .. } | Op::MasterActive { .. } | Op::MasterEnded { .. } => {
                Doc::Masters
            }
            Op::WorkerSpawned { .. }
            | Op::WorkerTab { .. }
            | Op::WorkerRenamed { .. }
            | Op::WorkerTabClosed { .. }
            | Op::WorkerTranscript { .. }
            | Op::WrapStarted { .. }
            | Op::WrapCommitted { .. }
            | Op::WrapStepDone { .. }
            | Op::WorkerWrapped { .. } => Doc::Workers,
            Op::PaneOpened { .. } | Op::PaneStateSet { .. } | Op::PaneClosed { .. } => Doc::Panes,
            Op::DebugNoteSet { .. } | Op::DebugNoteRemoved { .. } => Doc::DebugNotes,
            Op::MemoryPut { .. }
            | Op::MemoryRemoved { .. }
            | Op::MemoryMoved { .. }
            | Op::DoneLogged { .. } => Doc::Memory,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Op::ProjectCreated { .. } => "ProjectCreated",
            Op::MasterStarted { .. } => "MasterStarted",
            Op::MasterActive { .. } => "MasterActive",
            Op::MasterEnded { .. } => "MasterEnded",
            Op::WorkerSpawned { .. } => "WorkerSpawned",
            Op::WorkerTab { .. } => "WorkerTab",
            Op::WorkerRenamed { .. } => "WorkerRenamed",
            Op::WorkerTabClosed { .. } => "WorkerTabClosed",
            Op::WorkerTranscript { .. } => "WorkerTranscript",
            Op::WrapStarted { .. } => "WrapStarted",
            Op::WrapCommitted { .. } => "WrapCommitted",
            Op::WrapStepDone { .. } => "WrapStepDone",
            Op::WorkerWrapped { .. } => "WorkerWrapped",
            Op::PaneOpened { .. } => "PaneOpened",
            Op::PaneStateSet { .. } => "PaneStateSet",
            Op::PaneClosed { .. } => "PaneClosed",
            Op::DebugNoteSet { .. } => "DebugNoteSet",
            Op::DebugNoteRemoved { .. } => "DebugNoteRemoved",
            Op::MemoryPut { .. } => "MemoryPut",
            Op::MemoryRemoved { .. } => "MemoryRemoved",
            Op::MemoryMoved { .. } => "MemoryMoved",
            Op::DoneLogged { .. } => "DoneLogged",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    Changed,
    Unchanged,
}

/// An op that conflicts with the state at apply time. The state is left as it was.
#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
#[error("{reason}")]
pub struct Rejection {
    pub reason: String,
    /// Set when a memory write lost a merge: its content must be kept aside, never dropped.
    pub conflict: Option<MemoryConflict>,
}

impl Rejection {
    fn new(reason: String) -> Rejection {
        Rejection {
            reason,
            conflict: None,
        }
    }
}

pub struct Reducer;

impl Reducer {
    /// Applies one intent. A rejection leaves `state` untouched; an op only reads and writes [`Op::doc`].
    pub fn reduce(
        state: &mut State,
        intent: &Intent,
        kit: &dyn MemoryKit,
    ) -> Result<Effect, Rejection> {
        match &intent.op {
            Op::ProjectCreated { project } => match &state.project {
                None => {
                    state.project = Some(project.clone());
                    Ok(Effect::Changed)
                }
                Some(current) if current.id == project.id => Ok(Effect::Unchanged),
                Some(current) => Err(Rejection::new(format!(
                    "this state dir belongs to project {}, not {}",
                    current.id, project.id
                ))),
            },
            Op::MasterStarted { master } => {
                if let Some(current) = state.masters.iter_mut().find(|m| m.id == master.id) {
                    return Ok(Self::set(current, master.clone()));
                }
                // A second start in the same pane is the same master announcing itself again.
                if state.masters.iter().any(|m| m.block == master.block) {
                    return Ok(Effect::Unchanged);
                }
                state.masters.push(master.clone());
                Ok(Effect::Changed)
            }
            Op::MasterActive { id, at } => {
                let Some(master) = state.masters.iter_mut().find(|m| &m.id == id) else {
                    return Ok(Effect::Unchanged);
                };
                let latest = master.last_active_at.max(*at);
                Ok(Self::set(&mut master.last_active_at, latest))
            }
            Op::MasterEnded { id } => Ok(Self::remove(&mut state.masters, |m| &m.id == id)),
            Op::WorkerSpawned { worker } => {
                let spawned = Worker {
                    spawned_by: Some(intent.id),
                    ..(**worker).clone()
                };
                let Some(current) = state.workers.iter_mut().find(|w| w.slug == worker.slug) else {
                    state.workers.push(spawned);
                    return Ok(Effect::Changed);
                };
                if current.spawned_by == Some(intent.id) {
                    return Ok(Effect::Unchanged);
                }
                if current.status != WorkerStatus::Wrapped {
                    return Err(Rejection::new(format!(
                        "worker {slug} is already active; its worktree {worktree} exists but is not tracked: \
                         remove it with `git worktree remove {worktree}`",
                        slug = worker.slug,
                        worktree = worker.worktree,
                    )));
                }
                *current = spawned;
                Ok(Effect::Changed)
            }
            Op::WorkerTab {
                slug,
                rex_session,
                block,
                window,
                tab,
            } => {
                let Some(worker) = state.workers.iter_mut().find(|w| &w.slug == slug) else {
                    return Err(Rejection::new(format!("no worker {slug}")));
                };
                let fields = (
                    Some(rex_session.clone()),
                    Some(block.clone()),
                    Some(window.clone()),
                    Some(tab.clone()),
                );
                let mut current = (
                    worker.rex_session.take(),
                    worker.block.take(),
                    worker.window.take(),
                    worker.tab.take(),
                );
                let effect = Self::set(&mut current, fields);
                (worker.rex_session, worker.block, worker.window, worker.tab) = current;
                Ok(effect)
            }
            Op::WorkerRenamed { slug, kind, title } => {
                let worker = Self::worker(state, slug)?;
                let mut current = (
                    std::mem::take(&mut worker.kind),
                    std::mem::take(&mut worker.title),
                );
                let effect = Self::set(&mut current, (kind.clone(), title.clone()));
                (worker.kind, worker.title) = current;
                Ok(effect)
            }
            Op::WorkerTabClosed { slug, block } => {
                let worker = Self::worker(state, slug)?;
                if worker.block.as_ref() != Some(block) {
                    return Ok(Effect::Unchanged);
                }
                Ok(Self::set(&mut worker.tab, Some("closed".to_owned())))
            }
            Op::WorkerTranscript { slug, file } => {
                let worker = Self::worker(state, slug)?;
                Ok(Self::set(&mut worker.omp_session_file, Some(file.clone())))
            }
            Op::WrapStarted { slug, result, at } => {
                let worker = Self::worker(state, slug)?;
                if worker
                    .wrap
                    .as_ref()
                    .is_some_and(|wrap| wrap.committed_at.is_some())
                {
                    return Ok(Effect::Unchanged);
                }
                let next = WrapProgress {
                    result: *result,
                    started_at: worker.wrap.as_ref().map_or(*at, |wrap| wrap.started_at),
                    committed_at: None,
                    steps_done: Vec::new(),
                };
                Ok(Self::set(&mut worker.wrap, Some(next)))
            }
            Op::WrapCommitted { slug, result, at } => {
                let worker = Self::worker(state, slug)?;
                if worker.status == WorkerStatus::Wrapped {
                    return Ok(Effect::Unchanged);
                }
                let previous = worker.wrap.take();
                let next = WrapProgress {
                    result: previous
                        .as_ref()
                        .filter(|wrap| wrap.committed_at.is_some())
                        .map_or(*result, |wrap| wrap.result),
                    started_at: previous.as_ref().map_or(*at, |wrap| wrap.started_at),
                    committed_at: Some(
                        previous
                            .as_ref()
                            .and_then(|wrap| wrap.committed_at)
                            .unwrap_or(*at),
                    ),
                    steps_done: previous
                        .as_ref()
                        .map(|wrap| wrap.steps_done.clone())
                        .unwrap_or_default(),
                };
                let changed =
                    previous.as_ref() != Some(&next) || worker.status != WorkerStatus::Wrapping;
                worker.wrap = Some(next);
                worker.status = WorkerStatus::Wrapping;
                Ok(if changed {
                    Effect::Changed
                } else {
                    Effect::Unchanged
                })
            }
            Op::WrapStepDone { slug, step } => {
                let worker = Self::worker(state, slug)?;
                let Some(wrap) = worker
                    .wrap
                    .as_mut()
                    .filter(|wrap| wrap.committed_at.is_some())
                else {
                    return Err(Rejection::new(format!(
                        "worker {slug} has no committed wrap"
                    )));
                };
                if wrap.steps_done.contains(step) {
                    return Ok(Effect::Unchanged);
                }
                wrap.steps_done.push(*step);
                Ok(Effect::Changed)
            }
            Op::WorkerWrapped { slug, result, at } => {
                let worker = Self::worker(state, slug)?;
                let next = (
                    WorkerStatus::Wrapped,
                    Some(worker.wrapped_at.unwrap_or(*at)),
                    Some(result.as_str().to_owned()),
                );
                let mut current = (worker.status, worker.wrapped_at, worker.result.take());
                let effect = Self::set(&mut current, next);
                (worker.status, worker.wrapped_at, worker.result) = current;
                Ok(effect)
            }
            Op::PaneOpened { pane } => {
                match state.panes.iter_mut().find(|p| p.pane_id == pane.pane_id) {
                    Some(current) => Ok(Self::set(current, pane.clone())),
                    None => {
                        state.panes.push(pane.clone());
                        Ok(Effect::Changed)
                    }
                }
            }
            Op::PaneStateSet {
                pane_id,
                state: pane_state,
                done_at,
            } => {
                // A late update for a pane already closed changes nothing.
                let Some(pane) = state.panes.iter_mut().find(|p| &p.pane_id == pane_id) else {
                    return Ok(Effect::Unchanged);
                };
                let mut current = (pane.state, pane.done_at);
                let effect = Self::set(&mut current, (*pane_state, *done_at));
                (pane.state, pane.done_at) = current;
                Ok(effect)
            }
            Op::PaneClosed { pane_id } => {
                Ok(Self::remove(&mut state.panes, |p| &p.pane_id == pane_id))
            }
            Op::DebugNoteSet { key, text } => match state.debug_notes.get(key) {
                Some(current) if current == text => Ok(Effect::Unchanged),
                _ => {
                    state.debug_notes.insert(key.clone(), text.clone());
                    Ok(Effect::Changed)
                }
            },
            Op::DebugNoteRemoved { key } => match state.debug_notes.remove(key) {
                Some(_) => Ok(Effect::Changed),
                None => Err(Rejection::new(format!("no debug note {key}"))),
            },
            Op::MemoryPut {
                path,
                base,
                content,
            } => Self::memory_put(state, path, base.as_deref(), content, kit),
            Op::MemoryRemoved { path, base } => match state.memory.get(path) {
                None => Ok(Effect::Unchanged),
                Some(current) if current == base => {
                    state.memory.remove(path);
                    Ok(Effect::Changed)
                }
                Some(_) => Err(Rejection::new(format!(
                    "{path} changed since this removal's base; it is kept"
                ))),
            },
            Op::MemoryMoved { from, to } => {
                match (state.memory.get(from).cloned(), state.memory.get(to)) {
                    (None, Some(_)) => Ok(Effect::Unchanged),
                    (Some(_), Some(_)) if from == to => Ok(Effect::Unchanged),
                    (None, None) => Err(Rejection::new(format!("no memory file {from}"))),
                    (Some(moved), Some(target)) if *target != moved => Err(Rejection::new(
                        format!("cannot move {from}: {to} exists with other content"),
                    )),
                    (Some(moved), _) => {
                        state.memory.remove(from);
                        state.memory.insert(to.clone(), moved);
                        Ok(Effect::Changed)
                    }
                }
            }
            Op::DoneLogged { week, slug, line } => {
                let lines = state.done.entry(week.clone()).or_default();
                if lines.get(slug) == Some(line) {
                    return Ok(Effect::Unchanged);
                }
                lines.insert(slug.clone(), line.clone());
                Ok(Effect::Changed)
            }
        }
    }

    /// Folds intents in id order, skipping rejected ones, as the core would apply them.
    pub fn fold<'a>(
        state: &mut State,
        intents: impl IntoIterator<Item = &'a Intent>,
        kit: &dyn MemoryKit,
    ) {
        let mut sorted: Vec<&Intent> = intents.into_iter().collect();
        sorted.sort_by_key(|intent| intent.id);
        for intent in sorted {
            let _ = Self::reduce(state, intent, kit);
        }
    }

    fn memory_put(
        state: &mut State,
        path: &str,
        base: Option<&str>,
        content: &str,
        kit: &dyn MemoryKit,
    ) -> Result<Effect, Rejection> {
        let current = state.memory.get(path).map(String::as_str);
        if current == Some(content) {
            return Ok(Effect::Unchanged);
        }
        let next = if current == base {
            content.to_owned()
        } else {
            kit.merge(base.unwrap_or(""), current.unwrap_or(""), content)
                .map_err(|_| Rejection {
                    reason: format!(
                        "{path} changed since this write's base and the merge conflicts; \
                         the current version is kept"
                    ),
                    conflict: Some(MemoryConflict {
                        path: path.to_owned(),
                        content: content.to_owned(),
                    }),
                })?
        };
        if current == Some(next.as_str()) {
            return Ok(Effect::Unchanged);
        }
        state.memory.insert(path.to_owned(), next);
        Ok(Effect::Changed)
    }

    fn worker<'s>(state: &'s mut State, slug: &str) -> Result<&'s mut Worker, Rejection> {
        state
            .workers
            .iter_mut()
            .find(|w| w.slug == slug)
            .ok_or_else(|| Rejection::new(format!("no worker {slug}")))
    }

    fn set<T: PartialEq>(slot: &mut T, value: T) -> Effect {
        if *slot == value {
            return Effect::Unchanged;
        }
        *slot = value;
        Effect::Changed
    }

    fn remove<T>(items: &mut Vec<T>, matches: impl Fn(&T) -> bool) -> Effect {
        let before = items.len();
        items.retain(|item| !matches(item));
        if items.len() == before {
            Effect::Unchanged
        } else {
            Effect::Changed
        }
    }
}

#[cfg(test)]
mod tests;
