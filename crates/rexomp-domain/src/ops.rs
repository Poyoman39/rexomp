//! Ops, the intents that carry them, and the pure reducer shared by the core and every overlay read (§12.5).
//!
//! Every op sets keyed fields to absolute values, so applying it twice gives the same state, and
//! folding an op the core already applied is harmless.

use serde::{Deserialize, Serialize};

use crate::ids::OpId;
use crate::memory::{MemoryConflict, MemoryKit};
use crate::naming::ROLE_SUB;
use crate::state::{
    AgentProcess, Doc, Master, Pane, PaneState, Project, RexompTab, RexompTabStatus, SideAgent,
    State, Sub, SubStatus, TabPr, WrapProgress,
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
    Ext,
    Core,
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
    RexompTabSpawned {
        rexomp_tab: Box<RexompTab>,
    },
    RexompTabRexTab {
        slug: String,
        rex_session: String,
        block: String,
        window: String,
        tab: String,
        /// What its agent was started with; a missing one keeps the recorded value.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
    },
    RexompTabRenamed {
        slug: String,
        kind: String,
        title: String,
    },
    /// Rex closed the rexompTab's tab (seen by the core's `rex events`).
    RexompTabRexTabClosed {
        slug: String,
        block: String,
    },
    /// The rexompTab's omp transcript, for respawn (pushed by the extension).
    RexompTabTranscript {
        slug: String,
        file: String,
    },
    /// The process its agent runs in, until its pane is another one.
    RexompTabAgent {
        slug: String,
        process: AgentProcess,
    },
    RexompTabPr {
        slug: String,
        pr: TabPr,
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
    RexompTabWrapped {
        slug: String,
        result: WrapResult,
        at: u64,
    },
    /// Forgets wrapped rexompTabs wrapped before `wrapped_before`; the done log keeps their history.
    RexompTabsPruned {
        wrapped_before: u64,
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
    /// Debug only: a harmless keyed note to watch intents flow (`rexomp debug note`).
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
    /// A new sub, or a finished one started again under the same id with a later `started_at`.
    SubStarted {
        sub: Box<Sub>,
    },
    SubBlockSet {
        id: String,
        block: Option<String>,
    },
    SubTranscript {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        transcript: String,
    },
    /// `Working` from a client puts a finished sub back to work; `Stopped` asks the core to close it.
    SubStatusSet {
        id: String,
        status: SubStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answer: Option<String>,
    },
    SubRemoved {
        id: String,
    },
    /// Starts it, or starts it again under the same id; a missing session or pane keeps the
    /// recorded one.
    SideAgentStarted {
        agent: Box<SideAgent>,
    },
    SideAgentTranscript {
        block: String,
        file: String,
    },
    SideAgentEnded {
        id: String,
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
            Op::RexompTabSpawned { .. }
            | Op::RexompTabRexTab { .. }
            | Op::RexompTabRenamed { .. }
            | Op::RexompTabRexTabClosed { .. }
            | Op::RexompTabTranscript { .. }
            | Op::RexompTabAgent { .. }
            | Op::RexompTabPr { .. }
            | Op::WrapStarted { .. }
            | Op::WrapCommitted { .. }
            | Op::WrapStepDone { .. }
            | Op::RexompTabWrapped { .. }
            | Op::RexompTabsPruned { .. } => Doc::RexompTabs,
            Op::PaneOpened { .. } | Op::PaneStateSet { .. } | Op::PaneClosed { .. } => Doc::Panes,
            Op::DebugNoteSet { .. } | Op::DebugNoteRemoved { .. } => Doc::DebugNotes,
            Op::MemoryPut { .. }
            | Op::MemoryRemoved { .. }
            | Op::MemoryMoved { .. }
            | Op::DoneLogged { .. } => Doc::Memory,
            Op::SubStarted { .. }
            | Op::SubBlockSet { .. }
            | Op::SubTranscript { .. }
            | Op::SubStatusSet { .. }
            | Op::SubRemoved { .. } => Doc::Subs,
            Op::SideAgentStarted { .. }
            | Op::SideAgentTranscript { .. }
            | Op::SideAgentEnded { .. } => Doc::SideAgents,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Op::ProjectCreated { .. } => "ProjectCreated",
            Op::MasterStarted { .. } => "MasterStarted",
            Op::MasterActive { .. } => "MasterActive",
            Op::MasterEnded { .. } => "MasterEnded",
            Op::RexompTabSpawned { .. } => "RexompTabSpawned",
            Op::RexompTabRexTab { .. } => "RexompTabRexTab",
            Op::RexompTabRenamed { .. } => "RexompTabRenamed",
            Op::RexompTabRexTabClosed { .. } => "RexompTabRexTabClosed",
            Op::RexompTabTranscript { .. } => "RexompTabTranscript",
            Op::RexompTabAgent { .. } => "RexompTabAgent",
            Op::RexompTabPr { .. } => "RexompTabPr",
            Op::WrapStarted { .. } => "WrapStarted",
            Op::WrapCommitted { .. } => "WrapCommitted",
            Op::WrapStepDone { .. } => "WrapStepDone",
            Op::RexompTabWrapped { .. } => "RexompTabWrapped",
            Op::RexompTabsPruned { .. } => "RexompTabsPruned",
            Op::PaneOpened { .. } => "PaneOpened",
            Op::PaneStateSet { .. } => "PaneStateSet",
            Op::PaneClosed { .. } => "PaneClosed",
            Op::DebugNoteSet { .. } => "DebugNoteSet",
            Op::DebugNoteRemoved { .. } => "DebugNoteRemoved",
            Op::MemoryPut { .. } => "MemoryPut",
            Op::MemoryRemoved { .. } => "MemoryRemoved",
            Op::MemoryMoved { .. } => "MemoryMoved",
            Op::DoneLogged { .. } => "DoneLogged",
            Op::SubStarted { .. } => "SubStarted",
            Op::SubBlockSet { .. } => "SubBlockSet",
            Op::SubTranscript { .. } => "SubTranscript",
            Op::SubStatusSet { .. } => "SubStatusSet",
            Op::SubRemoved { .. } => "SubRemoved",
            Op::SideAgentStarted { .. } => "SideAgentStarted",
            Op::SideAgentTranscript { .. } => "SideAgentTranscript",
            Op::SideAgentEnded { .. } => "SideAgentEnded",
        }
    }

    /// The memory files this op may change.
    pub fn memory_paths(&self) -> Vec<&str> {
        match self {
            Op::MemoryPut { path, .. } | Op::MemoryRemoved { path, .. } => vec![path],
            Op::MemoryMoved { from, to } if from != to => vec![from, to],
            Op::MemoryMoved { from, .. } => vec![from],
            _ => Vec::new(),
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
                    // Only the launch names the agent and its settings; the session's own report does not.
                    let launch = if master.agent.is_some() {
                        master
                    } else {
                        &*current
                    };
                    let next = Master {
                        agent: launch.agent.clone(),
                        model: launch.model.clone(),
                        effort: launch.effort.clone(),
                        defaults: launch.defaults.clone(),
                        ..master.clone()
                    };
                    return Ok(Self::set(current, next));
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
            Op::RexompTabSpawned { rexomp_tab } => {
                let spawned = RexompTab {
                    spawned_by: Some(intent.id),
                    ..(**rexomp_tab).clone()
                };
                let Some(current) = state
                    .rexomp_tabs
                    .iter_mut()
                    .find(|w| w.slug == rexomp_tab.slug)
                else {
                    state.rexomp_tabs.push(spawned);
                    return Ok(Effect::Changed);
                };
                if current.spawned_by == Some(intent.id) {
                    return Ok(Effect::Unchanged);
                }
                if current.status != RexompTabStatus::Wrapped && rexomp_tab.in_place {
                    return Err(Rejection::new(format!(
                        "rexompTab {slug} is already active: wrap it or pick another slug",
                        slug = rexomp_tab.slug,
                    )));
                }
                if current.status != RexompTabStatus::Wrapped {
                    return Err(Rejection::new(format!(
                        "rexompTab {slug} is already active; its worktree {worktree} exists but is not tracked: \
                         remove it with `git worktree remove {worktree}`",
                        slug = rexomp_tab.slug,
                        worktree = rexomp_tab.worktree,
                    )));
                }
                *current = spawned;
                Ok(Effect::Changed)
            }
            Op::RexompTabRexTab {
                slug,
                rex_session,
                block,
                window,
                tab,
                model,
                effort,
            } => {
                let Some(rexomp_tab) = state.rexomp_tabs.iter_mut().find(|w| &w.slug == slug)
                else {
                    return Err(Rejection::new(format!("no rexompTab {slug}")));
                };
                if rexomp_tab.rex_session.as_ref() == Some(rex_session)
                    && rexomp_tab.block.as_ref() == Some(block)
                    && rexomp_tab.window.as_ref() == Some(window)
                    && rexomp_tab.tab.as_ref() == Some(tab)
                    && (model.is_none() || &rexomp_tab.model == model)
                    && (effort.is_none() || &rexomp_tab.effort == effort)
                {
                    return Ok(Effect::Unchanged);
                }
                if rexomp_tab.block.as_ref() != Some(block) {
                    rexomp_tab.agent_process = None;
                }
                rexomp_tab.rex_session = Some(rex_session.clone());
                rexomp_tab.block = Some(block.clone());
                rexomp_tab.window = Some(window.clone());
                rexomp_tab.tab = Some(tab.clone());
                if model.is_some() {
                    rexomp_tab.model.clone_from(model);
                }
                if effort.is_some() {
                    rexomp_tab.effort.clone_from(effort);
                }
                Ok(Effect::Changed)
            }
            Op::RexompTabRenamed { slug, kind, title } => {
                let rexomp_tab = Self::rexomp_tab(state, slug)?;
                if &rexomp_tab.kind == kind && &rexomp_tab.title == title {
                    return Ok(Effect::Unchanged);
                }
                rexomp_tab.kind.clone_from(kind);
                rexomp_tab.title.clone_from(title);
                Ok(Effect::Changed)
            }
            Op::RexompTabRexTabClosed { slug, block } => {
                let rexomp_tab = Self::rexomp_tab(state, slug)?;
                if rexomp_tab.block.as_ref() != Some(block) {
                    return Ok(Effect::Unchanged);
                }
                Ok(Self::set(
                    &mut rexomp_tab.tab,
                    Some(RexompTab::TAB_CLOSED.to_owned()),
                ))
            }
            Op::RexompTabTranscript { slug, file } => {
                let rexomp_tab = Self::rexomp_tab(state, slug)?;
                Ok(Self::set(&mut rexomp_tab.session_file, Some(file.clone())))
            }
            Op::RexompTabAgent { slug, process } => {
                let rexomp_tab = Self::rexomp_tab(state, slug)?;
                Ok(Self::set(&mut rexomp_tab.agent_process, Some(*process)))
            }
            Op::RexompTabPr { slug, pr } => {
                let rexomp_tab = Self::rexomp_tab(state, slug)?;
                Ok(Self::set(&mut rexomp_tab.pr, Some(pr.clone())))
            }
            Op::WrapStarted { slug, result, at } => {
                let rexomp_tab = Self::rexomp_tab(state, slug)?;
                if rexomp_tab
                    .wrap
                    .as_ref()
                    .is_some_and(|wrap| wrap.committed_at.is_some())
                {
                    return Ok(Effect::Unchanged);
                }
                let next = WrapProgress {
                    result: *result,
                    started_at: rexomp_tab.wrap.as_ref().map_or(*at, |wrap| wrap.started_at),
                    committed_at: None,
                    steps_done: Vec::new(),
                };
                Ok(Self::set(&mut rexomp_tab.wrap, Some(next)))
            }
            Op::WrapCommitted { slug, result, at } => {
                let rexomp_tab = Self::rexomp_tab(state, slug)?;
                if rexomp_tab.status == RexompTabStatus::Wrapped {
                    return Ok(Effect::Unchanged);
                }
                let previous = rexomp_tab.wrap.as_ref();
                let next = WrapProgress {
                    result: previous
                        .filter(|wrap| wrap.committed_at.is_some())
                        .map_or(*result, |wrap| wrap.result),
                    started_at: previous.map_or(*at, |wrap| wrap.started_at),
                    committed_at: Some(previous.and_then(|wrap| wrap.committed_at).unwrap_or(*at)),
                    steps_done: previous
                        .map(|wrap| wrap.steps_done.clone())
                        .unwrap_or_default(),
                };
                let changed =
                    previous != Some(&next) || rexomp_tab.status != RexompTabStatus::Wrapping;
                rexomp_tab.wrap = Some(next);
                rexomp_tab.status = RexompTabStatus::Wrapping;
                Ok(if changed {
                    Effect::Changed
                } else {
                    Effect::Unchanged
                })
            }
            Op::WrapStepDone { slug, step } => {
                let rexomp_tab = Self::rexomp_tab(state, slug)?;
                let Some(wrap) = rexomp_tab
                    .wrap
                    .as_mut()
                    .filter(|wrap| wrap.committed_at.is_some())
                else {
                    return Err(Rejection::new(format!(
                        "rexompTab {slug} has no committed wrap"
                    )));
                };
                if wrap.steps_done.contains(step) {
                    return Ok(Effect::Unchanged);
                }
                wrap.steps_done.push(*step);
                Ok(Effect::Changed)
            }
            Op::RexompTabWrapped { slug, result, at } => {
                let rexomp_tab = Self::rexomp_tab(state, slug)?;
                let wrapped_at = Some(rexomp_tab.wrapped_at.unwrap_or(*at));
                if rexomp_tab.status == RexompTabStatus::Wrapped
                    && rexomp_tab.wrapped_at == wrapped_at
                    && rexomp_tab.result == Some(*result)
                {
                    return Ok(Effect::Unchanged);
                }
                rexomp_tab.status = RexompTabStatus::Wrapped;
                rexomp_tab.wrapped_at = wrapped_at;
                rexomp_tab.result = Some(*result);
                Ok(Effect::Changed)
            }
            Op::RexompTabsPruned { wrapped_before } => {
                let wrapped = |tab: &RexompTab| tab.status == RexompTabStatus::Wrapped;
                let old: Vec<String> = state
                    .rexomp_tabs
                    .iter()
                    .filter(|tab| {
                        wrapped(tab) && tab.wrapped_at.is_some_and(|at| at < *wrapped_before)
                    })
                    .map(|tab| tab.slug.clone())
                    .collect();
                // A wrapped parent takes its wrapped children with it.
                Ok(Self::remove(&mut state.rexomp_tabs, |tab| {
                    old.contains(&tab.slug)
                        || wrapped(tab) && tab.parent.as_ref().is_some_and(|p| old.contains(p))
                }))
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
                if pane.state == *pane_state && pane.done_at == *done_at {
                    return Ok(Effect::Unchanged);
                }
                pane.state = *pane_state;
                pane.done_at = *done_at;
                Ok(Effect::Changed)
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
            Op::SubStarted { sub } => Self::sub_started(state, sub),
            Op::SubBlockSet { id, block } => {
                let sub = state
                    .subs
                    .get_mut(id)
                    .ok_or_else(|| Rejection::new(format!("no subagent {id}")))?;
                // The core gives up the block of a finished sub; a message woke this one first.
                let woken = block.is_none() && sub.status.is_running();
                if woken && intent.client.kind == ClientKind::Core {
                    return Ok(Effect::Unchanged);
                }
                Ok(Self::set(&mut sub.block, block.clone()))
            }
            Op::SubTranscript {
                id,
                session,
                transcript,
            } => {
                let Some(sub) = state.subs.get_mut(id) else {
                    return Ok(Effect::Unchanged);
                };
                let session = session.clone().or_else(|| sub.session.clone());
                if sub.session == session && sub.transcript.as_ref() == Some(transcript) {
                    return Ok(Effect::Unchanged);
                }
                sub.session = session;
                sub.transcript = Some(transcript.clone());
                Ok(Effect::Changed)
            }
            Op::SubStatusSet { id, status, answer } => {
                Self::sub_status(state, intent, id, *status, answer.as_ref())
            }
            Op::SubRemoved { id } => Ok(match state.subs.remove(id) {
                Some(_) => Effect::Changed,
                None => Effect::Unchanged,
            }),
            Op::SideAgentStarted { agent } => {
                let Some(current) = state.side_agents.iter_mut().find(|a| a.id == agent.id) else {
                    state.side_agents.push(SideAgent::clone(agent));
                    return Ok(Effect::Changed);
                };
                let next = SideAgent {
                    session_file: agent.session_file.clone().or(current.session_file.clone()),
                    pane: agent.pane.clone().or(current.pane.clone()),
                    ..SideAgent::clone(agent)
                };
                Ok(Self::set(current, next))
            }
            Op::SideAgentTranscript { block, file } => {
                let agent = state.side_agents.iter_mut().find(|a| &a.block == block);
                Ok(agent.map_or(Effect::Unchanged, |agent| {
                    Self::set(&mut agent.session_file, Some(file.clone()))
                }))
            }
            Op::SideAgentEnded { id } => Ok(Self::remove(&mut state.side_agents, |a| &a.id == id)),
        }
    }

    fn sub_started(state: &mut State, sub: &Sub) -> Result<Effect, Rejection> {
        if let Some(current) = state.subs.get(&sub.id) {
            if current.started_at >= sub.started_at {
                return Ok(Effect::Unchanged);
            }
            if current.status.is_running() {
                return Err(Rejection::new(format!(
                    "subagent {} is already running",
                    sub.id
                )));
            }
        }
        let caller = &sub.caller.block;
        if sub.caller.role == ROLE_SUB
            || state
                .subs
                .values()
                .any(|other| other.block.as_ref() == Some(caller))
        {
            return Err(Rejection::new(
                "a subagent cannot start a subagent".to_owned(),
            ));
        }
        if sub.status.is_running() {
            Self::sub_room(state, caller)?;
        }
        state.subs.insert(sub.id.clone(), sub.clone());
        Ok(Effect::Changed)
    }

    fn sub_status(
        state: &mut State,
        intent: &Intent,
        id: &str,
        status: SubStatus,
        answer: Option<&String>,
    ) -> Result<Effect, Rejection> {
        let Some(current) = state.subs.get(id) else {
            return Ok(Effect::Unchanged);
        };
        if !current.status.is_running() {
            // The first end wins, and only a client's message starts another turn: what the core
            // saw before that end came too late.
            if status != SubStatus::Working || intent.client.kind == ClientKind::Core {
                return Ok(Effect::Unchanged);
            }
            if current.block.is_none() {
                return Err(Rejection::new(format!("subagent {id} is closed")));
            }
            Self::sub_room(state, &current.caller.block)?;
        }
        let Some(sub) = state.subs.get_mut(id) else {
            return Ok(Effect::Unchanged);
        };
        if sub.status == status {
            return Ok(Effect::Unchanged);
        }
        if !sub.status.is_running() {
            sub.resumed_at = Some(intent.at);
        }
        sub.status = status;
        sub.ended_at = (!status.is_running()).then_some(intent.at);
        if let Some(answer) = answer {
            sub.answer = Some(answer.clone());
        }
        Ok(Effect::Changed)
    }

    fn sub_room(state: &State, caller: &str) -> Result<(), Rejection> {
        let running = state.running_subs(caller).count();
        if running >= Sub::MAX_RUNNING {
            return Err(Rejection::new(format!(
                "{running} running, wait for a ping"
            )));
        }
        Ok(())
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

    fn rexomp_tab<'s>(state: &'s mut State, slug: &str) -> Result<&'s mut RexompTab, Rejection> {
        state
            .rexomp_tabs
            .iter_mut()
            .find(|w| w.slug == slug)
            .ok_or_else(|| Rejection::new(format!("no rexompTab {slug}")))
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
