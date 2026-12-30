//! The panel of an agent's subagents: its rows, and when it ends.

use std::cmp::Reverse;
use std::path::Path;
use std::sync::atomic::Ordering;

use notify::{EventKind, RecursiveMode, Watcher};
use rexomp_agent::AgentKind;
use rexomp_client::layout::LayoutLock;
use rexomp_client::pane::{Native, PaneFiles};
use rexomp_domain::layout::Layout;
use rexomp_domain::ops::Op;
use rexomp_domain::ports::Rex;
use rexomp_domain::state::{PaneKind, PaneState, State, Sub, SubStatus};
use rexomp_memory::Kit;
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::intents::Intents;
use rexomp_store::overlay::Overlay;
use rexomp_tui::data::SourceData;
use serde_json::{Value, json};

use super::host::{DashHost, Refetch};
use crate::cli::shared::Shared;

pub(super) const VIEW: &str = "subagents";
pub(super) const SOURCE: &str = "agent.subagents";
const UNKNOWN: &str = "-";
/// The symbol and the name of a state.
const WORKING: (&str, &str) = ("●", "working");
const DONE: (&str, &str) = ("✔", "done");
/// The groups of the panel, as its definition names them.
const OPEN: &str = "open";
const CLOSED: &str = "closed";

/// The subagents of the agent in `anchor`: rexomp's, and those of its own harness.
struct Listed<'a> {
    state: &'a State,
    anchor: &'a str,
    natives: Vec<Native>,
}

impl Listed<'_> {
    /// Those asking the user first, then the running ones by start, then the last ended.
    fn subs(&self) -> Vec<&Sub> {
        let mut subs: Vec<&Sub> = self
            .state
            .subs
            .values()
            .filter(|sub| sub.caller.block == self.anchor)
            .collect();
        subs.sort_by_key(|sub| match sub.status {
            SubStatus::Blocked => (0, sub.turn_started_at()),
            status if status.is_running() => (1, sub.turn_started_at()),
            _ => (2, u64::MAX - sub.ended_at.unwrap_or_default()),
        });
        subs
    }

    fn is_sub_shown(&self, sub: &Sub) -> bool {
        self.state.panes.iter().any(|pane| {
            pane.kind == PaneKind::Sub
                && pane.anchor == self.anchor
                && sub.block.as_ref() == Some(&pane.block)
        })
    }

    fn is_native_shown(&self, native: &Native) -> bool {
        self.state.panes.iter().any(|pane| {
            pane.kind == PaneKind::Agent
                && pane.anchor == self.anchor
                && pane.key.as_ref() == Some(&native.key)
        })
    }

    /// A finished sub is open until its block closes.
    fn sub_group(sub: &Sub) -> &'static str {
        if sub.status.is_running() || sub.block.is_some() {
            OPEN
        } else {
            CLOSED
        }
    }

    fn native_group(native: &Native, shown: bool) -> &'static str {
        if native.ended_at.is_none() || shown {
            OPEN
        } else {
            CLOSED
        }
    }

    /// Whether the panel is still needed.
    fn is_busy(&self) -> bool {
        self.subs().into_iter().any(|sub| sub.status.is_running())
            || self
                .natives
                .iter()
                .any(|native| native.ended_at.is_none() || self.is_native_shown(native))
    }

    /// Whether a sub shows below the panel, which stays as long, but no longer.
    fn is_any_sub_shown(&self) -> bool {
        self.subs().into_iter().any(|sub| self.is_sub_shown(sub))
    }

    /// When the panel closes: as long after its last use as a finished pane does. A finished sub
    /// that shows closes on its own time, and the panel with it. `idle_since` is kept between calls.
    fn closes_at(&self, idle_since: &mut u64, now: u64) -> u64 {
        if self.is_busy() {
            *idle_since = u64::MAX;
            return u64::MAX;
        }
        *idle_since = (*idle_since).min(now);
        if self.is_any_sub_shown() {
            u64::MAX
        } else {
            *idle_since + Layout::CLOSE_MS
        }
    }

    /// The harness of the agent itself, so of its native subagents; only recorded for a master
    /// and a rexompTab.
    fn agent(&self) -> Option<AgentKind> {
        let tabs = self
            .state
            .rexomp_tabs
            .iter()
            .filter(|tab| tab.block.as_deref() == Some(self.anchor))
            .map(|tab| &tab.agent);
        let masters = self
            .state
            .masters
            .iter()
            .filter(|master| master.block == self.anchor)
            .map(|master| &master.agent);
        tabs.chain(masters)
            .next()
            .and_then(|agent| AgentKind::recorded(agent.as_deref()).ok())
    }
}

impl DashHost {
    pub(super) fn subagents(&self) -> Result<SourceData, String> {
        let state = self.state()?;
        let listed = self.listed(&state)?;
        self.plan_close(&listed, SystemClock.millis());
        let subs = listed.subs();
        let agent = listed.agent();
        let running = subs.iter().filter(|sub| sub.status.is_running()).count()
            + listed
                .natives
                .iter()
                .filter(|native| native.ended_at.is_none())
                .count();
        let blocked = subs
            .iter()
            .filter(|sub| sub.status == SubStatus::Blocked)
            .count();
        let (live, mut ended): (Vec<&Native>, Vec<&Native>) = listed
            .natives
            .iter()
            .partition(|native| native.ended_at.is_none());
        ended.sort_by_key(|native| Reverse(native.ended_at));
        let (busy, idle): (Vec<&Sub>, Vec<&Sub>) =
            subs.iter().partition(|sub| sub.status.is_running());
        let sub_row = |sub: &Sub| self.sub_row(sub, listed.is_sub_shown(sub));
        let native_row =
            |native: &Native| self.native_row(native, agent, listed.is_native_shown(native));
        let items = busy
            .into_iter()
            .map(sub_row)
            .chain(live.into_iter().map(native_row))
            .chain(idle.into_iter().map(sub_row))
            .chain(ended.into_iter().map(native_row))
            .collect();
        Ok(SourceData {
            items: Self::records(items).items,
            ..Self::meta(json!({ "running": running, "blocked": blocked }))
        })
    }

    fn listed<'s>(&'s self, state: &'s State) -> Result<Listed<'s>, String> {
        let anchor = self.anchor.as_deref().ok_or("no agent pane")?;
        Ok(Listed {
            state,
            anchor,
            natives: PaneFiles::natives(&self.dir, anchor),
        })
    }

    fn sub_row(&self, sub: &Sub, shown: bool) -> Value {
        let (symbol, state) = match sub.status {
            SubStatus::Starting => ("○", "starting"),
            SubStatus::Working => WORKING,
            SubStatus::Blocked => ("▲", "asking"),
            SubStatus::Done => DONE,
            SubStatus::Failed => ("✗", "failed"),
            SubStatus::Stopped => ("■", "stopped"),
        };
        let agent = AgentKind::parse(&sub.agent).ok();
        let transcript = sub.transcript.as_deref();
        let mut row = self.usage_row(agent, transcript, sub.model.clone());
        row["kind"] = json!("sub");
        row["via"] = json!("sub");
        row["id"] = json!(sub.id);
        row["name"] = json!(sub.name);
        row["title"] = json!(sub.title.as_ref().unwrap_or(&sub.name));
        row["definition"] = json!(sub.title.as_ref().map(|_| &sub.name));
        row["symbol"] = json!(symbol);
        row["state"] = json!(state);
        row["asks"] = json!(sub.status == SubStatus::Blocked);
        row["group"] = json!(Listed::sub_group(sub));
        row["effort"] = json!(sub.effort.as_deref().unwrap_or(UNKNOWN));
        row["shown"] = json!(shown);
        Self::set_time(&mut row, sub.turn_started_at(), sub.ended_at);
        row
    }

    fn native_row(&self, native: &Native, agent: Option<AgentKind>, shown: bool) -> Value {
        let agent = native
            .harness
            .as_deref()
            .and_then(|harness| AgentKind::parse(harness).ok())
            .or(agent);
        let transcript = native.transcript.to_str();
        let mut row = self.usage_row(agent, transcript, None);
        let effort = agent
            .zip(transcript)
            .and_then(|(agent, path)| self.transcript_effort(agent, path));
        row["kind"] = json!("native");
        row["via"] = json!("pane");
        row["id"] = json!(native.key);
        let (symbol, state) = if native.ended_at.is_some() {
            DONE
        } else {
            WORKING
        };
        row["name"] = json!(native.name);
        row["title"] = json!(native.name);
        row["definition"] = json!(native.agent_type);
        row["symbol"] = json!(symbol);
        row["state"] = json!(state);
        row["asks"] = json!(false);
        row["group"] = json!(Listed::native_group(native, shown));
        row["effort"] = json!(effort.as_deref().unwrap_or(UNKNOWN));
        row["shown"] = json!(shown);
        Self::set_time(&mut row, native.started_at, native.ended_at);
        row
    }

    fn usage_row(
        &self,
        agent: Option<AgentKind>,
        transcript: Option<&str>,
        model: Option<String>,
    ) -> Value {
        let known = agent.zip(transcript);
        let model =
            model.or_else(|| known.and_then(|(agent, path)| self.transcript_model(agent, path)));
        let usage = known.and_then(|(agent, path)| self.usage_of(agent, Path::new(path)));
        json!({
            "agent": agent.map(AgentKind::name),
            "model": model.as_deref().unwrap_or(UNKNOWN),
            "tokens": usage.map_or_else(|| UNKNOWN.to_owned(), |(tokens, _)| Self::tokens_text(tokens)),
            // Only omp's transcripts name a price.
            "cost": usage
                .filter(|(_, cost)| *cost > 0.0)
                .map_or_else(|| UNKNOWN.to_owned(), |(_, cost)| format!("${cost:.2}")),
        })
    }

    fn set_time(row: &mut Value, since: u64, ended_at: Option<u64>) {
        row["running"] = json!(ended_at.is_none());
        row["since"] = json!(since);
        row["seconds"] = json!(ended_at.map(|at| at.saturating_sub(since) / 1000));
    }

    fn plan_close(&self, listed: &Listed<'_>, now: u64) {
        let mut idle_since = self.idle_since.load(Ordering::Relaxed);
        let closes_at = listed.closes_at(&mut idle_since, now);
        self.idle_since.store(idle_since, Ordering::Relaxed);
        self.closes_at.store(closes_at, Ordering::Relaxed);
    }

    /// Whether the panel's time is up. Its row turns `closing` under the layout lock: a subagent
    /// started from then on opens another panel.
    pub(super) fn close_when_due(&self) -> bool {
        if SystemClock.millis() < self.closes_at.load(Ordering::Relaxed) {
            return false;
        }
        let Some(anchor) = self.anchor.as_deref() else {
            return true;
        };
        let Ok(session) = self.rex.session_inspect(anchor) else {
            return true;
        };
        let _lock = LayoutLock::acquire(&self.dir, &session.session_id);
        let Ok(read) = Overlay::read_state(&self.dir, &Kit) else {
            return true;
        };
        let state = read.state;
        if let Ok(listed) = self.listed(&state) {
            self.plan_close(&listed, SystemClock.millis());
            if self.closes_at.load(Ordering::Relaxed) == u64::MAX {
                return false;
            }
        }
        for pane in state
            .panes
            .iter()
            .filter(|pane| pane.kind == PaneKind::Panel && pane.anchor == anchor)
        {
            let closing = Op::PaneStateSet {
                pane_id: pane.pane_id.clone(),
                state: PaneState::Closing,
                done_at: None,
            };
            let _ = Intents::append(&self.dir, &SystemClock, Shared::client(), closing);
        }
        PaneFiles::forget_natives(&self.dir, anchor, SystemClock.millis());
        true
    }

    /// Native subagents are files, not state: `None` when those cannot be watched.
    pub(super) fn watch_natives(&self, refetch: Refetch) -> Option<notify::RecommendedWatcher> {
        let dir = PaneFiles::views(&self.dir);
        std::fs::create_dir_all(&dir).ok()?;
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                // A fetch reads these files: on Linux that is an event too.
                let is_read = event.is_ok_and(|event| matches!(event.kind, EventKind::Access(_)));
                if let Some(refetch) = refetch.get().filter(|_| !is_read) {
                    refetch(format!("builtin:{SOURCE}"));
                }
            })
            .ok()?;
        watcher.watch(&dir, RecursiveMode::NonRecursive).ok()?;
        Some(watcher)
    }
}

#[cfg(test)]
mod tests {
    use rexomp_client::pane::Native;
    use rexomp_domain::state::State;
    use serde_json::{Value, json};

    use super::Listed;

    const ANCHOR: &str = "block:caller";

    fn state(subs: &[(&str, &str, u64)], panes: &[Value]) -> State {
        let subs = subs.iter().map(|(id, status, at)| {
            let ended = matches!(*status, "done" | "failed" | "stopped").then_some(at);
            let sub = json!({
                "id": id, "name": id, "caller": {"block": ANCHOR, "role": "master"},
                "agent": "omp", "write": true, "cwd": "/", "rex_session": "s",
                "block": format!("block:{id}"), "status": status, "started_at": at, "ended_at": ended,
            });
            ((*id).to_owned(), serde_json::from_value(sub).unwrap())
        });
        State {
            subs: subs.collect(),
            panes: panes
                .iter()
                .map(|pane| serde_json::from_value(pane.clone()).unwrap())
                .collect(),
            ..State::default()
        }
    }

    fn pane(kind: &str, block: &str, key: Option<&str>) -> Value {
        json!({"pane_id": block, "block": block, "anchor": ANCHOR, "kind": kind, "label": "",
            "key": key, "state": "running", "created_at": 1})
    }

    fn native(ended_at: Option<u64>) -> Native {
        Native {
            key: "k".to_owned(),
            anchor: ANCHOR.to_owned(),
            name: "k".to_owned(),
            harness: None,
            agent_type: None,
            transcript: "/t.jsonl".into(),
            started_at: 1,
            ended_at,
        }
    }

    #[test]
    fn those_asking_come_first_then_the_running_then_the_last_ended() {
        let subs = [
            ("a", "done", 1),
            ("b", "working", 2),
            ("c", "failed", 3),
            ("d", "blocked", 4),
            ("e", "starting", 5),
        ];
        let state = state(&subs, &[]);
        let listed = Listed {
            state: &state,
            anchor: ANCHOR,
            natives: Vec::new(),
        };
        let ids: Vec<&str> = listed.subs().iter().map(|sub| sub.id.as_str()).collect();
        assert_eq!(ids, ["d", "b", "e", "c", "a"]);
        let other = Listed {
            anchor: "block:other",
            ..listed
        };
        assert!(other.subs().is_empty() && !other.is_busy());
    }

    #[test]
    fn an_ended_one_is_closed_without_a_block_or_a_view() {
        let mut state = state(
            &[("a", "done", 1), ("b", "done", 2), ("c", "starting", 3)],
            &[],
        );
        for id in ["b", "c"] {
            state.subs.get_mut(id).unwrap().block = None;
        }
        let groups = ["a", "b", "c"].map(|id| Listed::sub_group(&state.subs[id]));
        assert_eq!(groups, ["open", "closed", "open"]);

        let group = |panes: &[Value], ended_at: Option<u64>| {
            let native = native(ended_at);
            let listed = Listed {
                state: &self::state(&[], panes),
                anchor: ANCHOR,
                natives: Vec::new(),
            };
            Listed::native_group(&native, listed.is_native_shown(&native))
        };
        assert_eq!(group(&[], None), "open");
        assert_eq!(group(&[], Some(2)), "closed");
        let view = pane("agent", "block:v", Some("k"));
        assert_eq!(group(&[view], Some(2)), "open");
    }

    #[test]
    fn a_panel_is_needed_while_one_runs_or_a_native_view_shows() {
        let is_busy = |status: &str, panes: &[Value], natives: Vec<Native>| {
            let state = state(&[("a", status, 1)], panes);
            Listed {
                state: &state,
                anchor: ANCHOR,
                natives,
            }
            .is_busy()
        };
        assert!(!is_busy("done", &[], vec![native(Some(2))]));
        for status in ["starting", "working", "blocked"] {
            assert!(is_busy(status, &[], Vec::new()));
        }
        assert!(is_busy("done", &[], vec![native(None)]));
        let view = pane("agent", "block:v", Some("k"));
        assert!(is_busy("done", &[view], vec![native(Some(2))]));
    }

    #[test]
    fn a_panel_closes_15_s_after_the_last_end_with_the_sub_that_shows() {
        let mut idle_since = u64::MAX;
        let mut closes_at = |status: &str, panes: &[Value], now: u64| {
            let state = state(&[("a", status, 1)], panes);
            let natives = vec![native(Some(2))];
            let listed = Listed {
                state: &state,
                anchor: ANCHOR,
                natives,
            };
            listed.closes_at(&mut idle_since, now)
        };
        let shown = [pane("sub", "block:a", None)];
        assert_eq!(closes_at("working", &shown, 1_000), u64::MAX);
        assert_eq!(closes_at("done", &shown, 2_000), u64::MAX);
        // The sub closes on time, or later when the user wrote in it: the panel does not wait more.
        assert_eq!(closes_at("done", &[], 17_010), 17_000);
        assert_eq!(closes_at("done", &[], 40_000), 17_000);
        // A native view is no finished pane: the time counts from when it is hidden.
        let view = [pane("agent", "block:v", Some("k"))];
        assert_eq!(closes_at("done", &view, 41_000), u64::MAX);
        assert_eq!(closes_at("done", &[], 42_000), 57_000);
    }
}
