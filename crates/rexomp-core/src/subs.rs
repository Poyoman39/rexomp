//! The life of subs: their end, their questions and their pings. [`Subs::step`] compares the state
//! with what Rex reported and says what to do next. Every ping's id is made from what caused it, so
//! a step repeated after a crash posts nothing twice.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use rexomp_client::answer::LastAnswer;
use rexomp_domain::calendar::Utc;
use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::naming::ROLE_REXOMP_TAB;
use rexomp_domain::ops::Op;
use rexomp_domain::state::{PaneKind, State, Sub, SubCaller, SubStatus};
use rexomp_exec::atomic::Atomic;
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;
use serde_json::Value;

use crate::server::{Hub, Records};

/// How long a sub must stay done before it ended: an agent wakes again right after its last
/// background job ends, or for a message just delivered to it.
const SETTLE: Duration = Duration::from_secs(1);
/// A sub without a block for this long will never get one: its start died.
const START: u64 = 60_000;
/// How long a finished sub waits for a follow-up in memory, about 300 MB, before its block closes.
const KEEP: u64 = 5 * 60_000;
/// Characters of the answer a ping carries; the file has all of it.
const PING_CHARS: usize = 600;

#[derive(Default, PartialEq, Debug)]
pub(crate) struct Step {
    pub(crate) ops: Vec<Op>,
    /// Blocks to close.
    pub(crate) close: Vec<String>,
    /// Blocks to look at in Rex, answered once each through [`Subs::looked`].
    pub(crate) look: Vec<String>,
}

pub(crate) struct Now {
    pub(crate) at: Instant,
    pub(crate) millis: u64,
}

/// An agent that says it is done, until that is its end.
struct Settling {
    since: Instant,
    /// When Rex heard it, the same after a restart of the core.
    done_at: u64,
}

#[derive(Default)]
pub(crate) struct Subs {
    settling: BTreeMap<String, Settling>,
    /// Blocks Rex closed.
    gone: BTreeSet<String>,
    /// When the block of a finished sub was last seen on the screen or at work (Unix ms).
    in_use: BTreeMap<String, u64>,
    /// Blocks past their time: whether Rex said that they are hidden, or was only asked.
    looks: BTreeMap<String, bool>,
    /// Blocks given up by the last step, closed once the state agrees: a message may have put
    /// their sub back to work first.
    closing: Vec<(String, String)>,
    next_close: Option<Instant>,
}

impl Subs {
    pub(crate) fn seen(&mut self, blocks: impl IntoIterator<Item = String>, millis: u64) {
        self.in_use
            .extend(blocks.into_iter().map(|block| (block, millis)));
    }

    /// Rex's answer to [`Step::look`], `None` when it gave none.
    pub(crate) fn looked(&mut self, block: String, hidden: Option<bool>, millis: u64) {
        // Forgotten when it was used since the question.
        let Some(look) = self.looks.get_mut(&block) else {
            return;
        };
        if hidden == Some(true) {
            *look = true;
        } else {
            self.looks.remove(&block);
            self.seen([block], millis);
        }
    }

    pub(crate) fn closed(&mut self, blocks: impl IntoIterator<Item = String>) {
        self.gone.extend(blocks);
    }

    /// When the next step is due if nothing happens before.
    pub(crate) fn due(&self) -> Option<Instant> {
        self.settling
            .values()
            .map(|s| s.since + SETTLE)
            .chain(self.next_close)
            .min()
    }

    /// Its caller's own inbox: the masters' one is shared, and another could take the answer.
    pub(crate) fn inbox(caller: &SubCaller) -> InboxTarget {
        match &caller.slug {
            Some(slug) if caller.role == ROLE_REXOMP_TAB => InboxTarget::Tab(slug.clone()),
            _ => InboxTarget::Agent(caller.block.clone()),
        }
    }

    /// Subs with something left to follow: running, or finished with their block still open.
    pub(crate) fn open(state: &State) -> impl Iterator<Item = &Sub> {
        state
            .subs
            .values()
            .filter(|sub| sub.status.is_running() || sub.block.is_some())
    }

    /// What to do now. It converges: once its ops are applied, the same step does nothing.
    pub(crate) fn step(&mut self, dir: &StateDir, state: &State, hub: &Hub, now: &Now) -> Step {
        let mut turn = Turn {
            dir,
            state,
            step: Step::default(),
            ended: BTreeSet::new(),
            closing: Vec::new(),
        };
        turn.step.close = std::mem::take(&mut self.closing)
            .into_iter()
            .filter(|(id, block)| {
                let sub = state.subs.get(id);
                sub.and_then(|sub| sub.block.as_ref()) != Some(block)
            })
            .map(|(_, block)| block)
            .collect();
        self.next_close = None;
        for sub in Self::open(state) {
            if self.gone.contains(&sub.caller.block) {
                self.settling.remove(&sub.id);
                turn.orphaned(sub, &self.gone);
            } else if sub.status.is_running() {
                self.running(&mut turn, sub, hub, now);
            } else if let Some(block) = &sub.block {
                self.settling.remove(&sub.id);
                let gone = self.gone.contains(block);
                turn.finished(sub, block, gone);
                if sub.status == SubStatus::Done && !gone {
                    self.outstay(&mut turn, sub, block, hub, now);
                }
            }
        }
        turn.make_room();
        self.closing = std::mem::take(&mut turn.closing);
        let open: BTreeSet<&String> = Self::open(state)
            .filter(|sub| !sub.status.is_running())
            .filter_map(|sub| sub.block.as_ref())
            .collect();
        self.in_use.retain(|block, _| open.contains(block));
        self.looks.retain(|block, _| open.contains(block));
        self.forget_callers(dir, state);
        self.settling.retain(|id, _| {
            state
                .subs
                .get(id)
                .is_some_and(|sub| sub.status.is_running())
        });
        if Self::open(state).next().is_none() {
            self.gone.clear();
        }
        turn.step
    }

    /// Closes a finished sub that nobody uses, [`KEEP`] after its end or its last use. The state
    /// does not know a sub in its own tab, nor a new core what its agent does: Rex is asked first.
    fn outstay(&mut self, turn: &mut Turn<'_>, sub: &Sub, block: &str, hub: &Hub, now: &Now) {
        if turn.is_used(sub, block, &hub.records(block)) {
            self.looks.remove(block);
            self.seen([block.to_owned()], now.millis);
            return;
        }
        let used = self.in_use.get(block).copied().unwrap_or(0);
        let close_at = sub.ended_at.unwrap_or(0).max(used) + KEEP;
        if now.millis < close_at {
            self.looks.remove(block);
            let at = now.at + Duration::from_millis(close_at - now.millis);
            self.next_close = Some(self.next_close.map_or(at, |next| next.min(at)));
            return;
        }
        match self.looks.get(block) {
            Some(true) => turn.close(sub, block, false),
            Some(false) => {}
            None => {
                self.looks.insert(block.to_owned(), false);
                turn.step.look.push(block.to_owned());
            }
        }
    }

    fn running<'a>(&mut self, turn: &mut Turn<'a>, sub: &'a Sub, hub: &Hub, now: &Now) {
        let Some(block) = &sub.block else {
            let late = now.millis.saturating_sub(sub.turn_started_at()) > START;
            if sub.status != SubStatus::Starting || late {
                turn.lost(sub);
            }
            return;
        };
        if self.gone.contains(block) {
            match self.settling.remove(&sub.id) {
                Some(settling) => turn.done(sub, settling.done_at),
                None => turn.set(sub, SubStatus::Failed, None),
            }
            return;
        }
        let records = hub.records(block);
        let own = records.own.as_ref();
        let state = own
            .and_then(|own| own["state"].as_str())
            .unwrap_or_default();
        if state == "done" {
            let done_at = Self::updated_at(own).unwrap_or_else(|| sub.turn_started_at());
            if !turn.is_end(sub, &records, done_at) {
                self.settling.remove(&sub.id);
                return;
            }
            let settling = self.settling.entry(sub.id.clone()).or_insert(Settling {
                since: now.at,
                done_at,
            });
            if now.at >= settling.since + SETTLE {
                turn.done(sub, settling.done_at);
                self.settling.remove(&sub.id);
            }
            return;
        }
        self.settling.remove(&sub.id);
        match state {
            "blocked" | "question" | "error" => {
                if sub.status != SubStatus::Blocked {
                    let at = Self::updated_at(own).unwrap_or(now.millis);
                    turn.blocked(sub, state, own, at);
                }
            }
            "working" => turn.set(sub, SubStatus::Working, None),
            // Idle: just started, or interrupted.
            _ if sub.status == SubStatus::Blocked => turn.set(sub, SubStatus::Working, None),
            _ => {}
        }
    }

    fn updated_at(record: Option<&Value>) -> Option<u64> {
        Utc::parse_rfc3339(record?["updated_at"].as_str()?)
    }

    fn forget_callers(&self, dir: &StateDir, state: &State) {
        let targets = state
            .subs
            .values()
            .filter(|sub| self.gone.contains(&sub.caller.block))
            .map(|sub| Self::inbox(&sub.caller))
            .filter(|target| matches!(target, InboxTarget::Agent(_)));
        for target in targets {
            if let Err(error) = Inbox::remove(dir, &target) {
                tracing::warn!("removing the inbox of a closed agent: {error}");
            }
        }
    }
}

/// One step being made.
struct Turn<'a> {
    dir: &'a StateDir,
    state: &'a State,
    step: Step,
    /// Subs this step ends, which the state still shows running.
    ended: BTreeSet<&'a str>,
    /// Sub ids and the blocks they give up.
    closing: Vec<(String, String)>,
}

impl<'a> Turn<'a> {
    fn is_used(&self, sub: &Sub, block: &str, records: &Records) -> bool {
        let is_shown = self
            .state
            .panes
            .iter()
            .any(|pane| pane.kind == PaneKind::Sub && pane.block == block);
        let state = records
            .own
            .as_ref()
            .and_then(|own| own["state"].as_str())
            .unwrap_or_default();
        is_shown
            || records.job_working
            || matches!(state, "working" | "blocked" | "question")
            || Inbox::in_flight(self.dir, &InboxTarget::Sub(sub.id.clone())).unwrap_or(true)
    }

    fn is_end(&self, sub: &Sub, records: &Records, done_at: u64) -> bool {
        done_at >= sub.turn_started_at()
            && !records.job_working
            && !Inbox::in_flight(self.dir, &InboxTarget::Sub(sub.id.clone())).unwrap_or(false)
    }

    fn set(&mut self, sub: &'a Sub, status: SubStatus, answer: Option<String>) {
        if sub.status == status {
            return;
        }
        if !status.is_running() {
            self.ended.insert(&sub.id);
        }
        self.step.ops.push(Op::SubStatusSet {
            id: sub.id.clone(),
            status,
            answer,
        });
    }

    fn block_closed(&mut self, sub: &Sub) {
        self.step.ops.push(Op::SubBlockSet {
            id: sub.id.clone(),
            block: None,
        });
    }

    fn done(&mut self, sub: &'a Sub, done_at: u64) {
        let (text, file) = match self.answer(sub) {
            Ok(Some((start, file))) => {
                let path = self.dir.path().join(&file);
                (format!("{start} ({})", path.display()), Some(file))
            }
            Ok(None) => (
                "finished without an answer in its transcript.".to_owned(),
                None,
            ),
            Err(error) => {
                tracing::warn!("the answer of subagent {}: {error}", sub.id);
                (
                    format!("finished, but its answer cannot be read: {error}."),
                    None,
                )
            }
        };
        self.ended.insert(&sub.id);
        self.ping(sub, done_at, &text);
        self.set(sub, SubStatus::Done, file);
    }

    /// Writes `answer.md`; the start of the answer and the file, relative to the state dir.
    fn answer(&self, sub: &Sub) -> io::Result<Option<(String, String)>> {
        let Some(transcript) = &sub.transcript else {
            return Ok(None);
        };
        let since = sub.turn_started_at();
        let Some(answer) = LastAnswer::read(&sub.agent, Path::new(transcript), since)? else {
            return Ok(None);
        };
        let folder = self.dir.sub(&sub.id);
        std::fs::create_dir_all(&folder)?;
        let path = folder.join("answer.md");
        Atomic::write(&self.dir.tmp(), &path, format!("{answer}\n").as_bytes())?;
        let file = path.strip_prefix(self.dir.path()).unwrap_or(&path);
        Ok(Some((Self::start(&answer), file.display().to_string())))
    }

    fn start(text: &str) -> String {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        match text.char_indices().nth(PING_CHARS) {
            Some((at, _)) => format!("{}…", &text[..at]),
            None => text,
        }
    }

    fn blocked(&mut self, sub: &'a Sub, state: &str, own: Option<&Value>, at: u64) {
        let said = own
            .and_then(|own| own["msg"].as_str().or_else(|| own["title"].as_str()))
            .map(|text| format!(": {}", Self::start(text)))
            .unwrap_or_default();
        let what = if state == "error" {
            "stopped on an error"
        } else {
            "is blocked and waits for the user"
        };
        let text = format!(
            "{what}{said}. The user can answer in its pane: `rexomp sub show {}`.",
            sub.id
        );
        self.ping(sub, at, &text);
        self.set(sub, SubStatus::Blocked, None);
    }

    /// Running with no block and no start under way.
    fn lost(&mut self, sub: &'a Sub) {
        self.ended.insert(&sub.id);
        self.ping(sub, sub.turn_started_at(), "failed: its pane is closed.");
        self.set(sub, SubStatus::Failed, None);
    }

    /// A finished sub whose block was still open. Stopped and failed ones are told here, from the
    /// state, whoever ended them.
    fn finished(&mut self, sub: &'a Sub, block: &str, gone: bool) {
        let told = match sub.status {
            SubStatus::Stopped => Some("was stopped before it answered."),
            SubStatus::Failed => Some("failed: its pane closed before it answered."),
            _ => None,
        };
        if let Some(text) = told {
            self.ping(sub, sub.ended_at.unwrap_or(sub.started_at), text);
            self.close(sub, block, gone);
        } else if gone {
            self.block_closed(sub);
        }
    }

    fn close(&mut self, sub: &Sub, block: &str, gone: bool) {
        self.block_closed(sub);
        if !gone {
            self.closing.push((sub.id.clone(), block.to_owned()));
        }
    }

    /// Its caller closed. Only a rexompTab can come back and read about it: once, when its block is
    /// given up, or at once without one.
    fn orphaned(&mut self, sub: &'a Sub, gone: &BTreeSet<String>) {
        let is_running = sub.status.is_running();
        if is_running {
            self.set(sub, SubStatus::Stopped, None);
        }
        let is_told = match &sub.block {
            Some(_) => sub.status == SubStatus::Stopped,
            None => is_running,
        };
        if is_told && matches!(Subs::inbox(&sub.caller), InboxTarget::Tab(_)) {
            let text = "was stopped: the tab that started it closed.";
            self.ping(sub, sub.ended_at.unwrap_or(sub.turn_started_at()), text);
        }
        if let Some(block) = sub.block.as_ref().filter(|_| !is_running) {
            self.close(sub, block, gone.contains(block));
        }
    }

    /// A caller's finished subs stay open for a follow-up while it has room for them.
    fn make_room(&mut self) {
        let mut callers: BTreeMap<&str, Vec<&Sub>> = BTreeMap::new();
        for sub in Subs::open(self.state) {
            callers.entry(&sub.caller.block).or_default().push(sub);
        }
        for mut open in callers.into_values() {
            let excess = open.len().saturating_sub(Sub::MAX_RUNNING);
            open.retain(|sub| sub.status == SubStatus::Done);
            open.sort_by_key(|sub| sub.ended_at);
            for sub in open.into_iter().take(excess) {
                let closing = self
                    .step
                    .ops
                    .iter()
                    .any(|op| matches!(op, Op::SubBlockSet { id, .. } if *id == sub.id));
                if let Some(block) = sub.block.as_ref().filter(|_| !closing) {
                    self.close(sub, block, false);
                }
            }
        }
    }

    fn ping(&self, sub: &Sub, at: u64, text: &str) {
        let running = self
            .state
            .running_subs(&sub.caller.block)
            .filter(|other| other.id != sub.id && !self.ended.contains(other.id.as_str()))
            .count();
        let end = if text.ends_with('.') { "" } else { "." };
        let message = InboxMessage {
            id: OpId::next(at, Self::hash(&sub.id), None).to_string(),
            kind: MessageKind::Sub,
            from: format!("{} ({})", sub.name, sub.id),
            text: format!("{text}{end} {running} still running."),
            reference: None,
        };
        if let Err(error) = Inbox::post_to(self.dir, &Subs::inbox(&sub.caller), &message) {
            tracing::warn!("the ping of subagent {}: {error}", sub.id);
        }
    }

    fn hash(text: &str) -> u128 {
        text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u128::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
    }
}

#[cfg(test)]
mod tests;
