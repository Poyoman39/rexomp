//! Ops, the intents that carry them, and the pure reducer shared by the core and every overlay read (§12.5).
//!
//! Every op sets keyed fields to absolute values, so applying it twice gives the same state, and
//! folding an op the core already applied is harmless.

use serde::{Deserialize, Serialize};

use crate::ids::OpId;
use crate::state::{Doc, Master, Pane, PaneState, Project, State, Worker, WorkerStatus};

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
}

impl Op {
    /// The only state file this op may change.
    pub fn doc(&self) -> Doc {
        match self {
            Op::ProjectCreated { .. } => Doc::Project,
            Op::MasterStarted { .. } | Op::MasterActive { .. } | Op::MasterEnded { .. } => {
                Doc::Masters
            }
            Op::WorkerSpawned { .. } | Op::WorkerTab { .. } => Doc::Workers,
            Op::PaneOpened { .. } | Op::PaneStateSet { .. } | Op::PaneClosed { .. } => Doc::Panes,
            Op::DebugNoteSet { .. } | Op::DebugNoteRemoved { .. } => Doc::DebugNotes,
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
            Op::PaneOpened { .. } => "PaneOpened",
            Op::PaneStateSet { .. } => "PaneStateSet",
            Op::PaneClosed { .. } => "PaneClosed",
            Op::DebugNoteSet { .. } => "DebugNoteSet",
            Op::DebugNoteRemoved { .. } => "DebugNoteRemoved",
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
}

impl Rejection {
    fn new(reason: String) -> Rejection {
        Rejection { reason }
    }
}

pub struct Reducer;

impl Reducer {
    /// Applies one intent. A rejection leaves `state` untouched; an op only reads and writes [`Op::doc`].
    pub fn reduce(state: &mut State, intent: &Intent) -> Result<Effect, Rejection> {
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
        }
    }

    /// Folds intents in id order, skipping rejected ones, as the core would apply them.
    pub fn fold<'a>(state: &mut State, intents: impl IntoIterator<Item = &'a Intent>) {
        let mut sorted: Vec<&Intent> = intents.into_iter().collect();
        sorted.sort_by_key(|intent| intent.id);
        for intent in sorted {
            let _ = Self::reduce(state, intent);
        }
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
