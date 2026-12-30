use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rexomp_client::lifecycle::agent_pane::AgentPane;
use rexomp_client::lifecycle::{Console, Ctx, Env};
use rexomp_config::triggers::TriggerFiles;
use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::ops::ClientInfo;
use rexomp_domain::ports::WorktreeEntry;
use rexomp_domain::state::{RexompTab, RexompTabStatus, State};
use rexomp_domain::trigger::{self, Action, Event, Source, SpawnTemplates, Trigger};
use rexomp_exec::{Cmd, Runner, System};
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;
use rexomp_store::triggers::{FIRED_EVENTS, FiredEvent, TriggerRecord, hash_output};
use serde_json::Value;

use crate::plugins::Hosting;
use crate::session::{Session, Spawn};

const ISSUES: &str = "issues";
const NOTION_PREFIX: &str = "notion.";
const DRAFTS: &str = "drafts";
const MASTER: &str = "master";
const PANE: &str = "pane";
const TRIGGER: &str = "trigger";
const REXOMP_TAB: &str = "rexomp_tab";

pub struct TriggerSetup {
    pub files: TriggerFiles,
    pub session: Session,
}

struct Log;

impl Console for Log {
    fn out(&mut self, line: &str) {
        tracing::info!("{line}");
    }
    fn warn(&mut self, line: &str) {
        tracing::warn!("{line}");
    }
}

struct Poller {
    setup: Arc<TriggerSetup>,
    dir: StateDir,
    plugins: Arc<Hosting>,
}

pub(crate) struct Scheduler {
    poller: Arc<Poller>,
    triggers: Vec<Trigger>,
    due: BTreeMap<String, Instant>,
    running: BTreeMap<String, JoinHandle<()>>,
}

impl Scheduler {
    pub(crate) fn new(setup: TriggerSetup, dir: StateDir, plugins: Arc<Hosting>) -> Scheduler {
        let poller = Arc::new(Poller {
            setup: Arc::new(setup),
            dir,
            plugins,
        });
        Scheduler {
            triggers: Self::load(&poller.setup.files, &[]),
            poller,
            due: BTreeMap::new(),
            running: BTreeMap::new(),
        }
    }

    pub(crate) fn root(&self) -> &Path {
        self.poller.setup.files.root()
    }

    pub(crate) fn reload(&mut self) {
        self.triggers = Self::load(&self.poller.setup.files, &self.triggers);
        let triggers = &self.triggers;
        self.due
            .retain(|id, _| triggers.iter().any(|trigger| &trigger.id == id));
    }

    fn load(files: &TriggerFiles, previous: &[Trigger]) -> Vec<Trigger> {
        let loaded = files.load();
        let broken: BTreeSet<&str> = loaded
            .errors
            .iter()
            .inspect(|error| tracing::warn!("trigger not loaded: {error}"))
            .map(|error| error.id.as_str())
            .collect();
        let kept = previous
            .iter()
            .filter(|trigger| broken.contains(trigger.id.as_str()))
            .cloned();
        loaded
            .triggers
            .into_iter()
            .map(|defined| defined.trigger)
            .chain(kept)
            .collect()
    }

    /// Starts the due triggers not still running; returns the time to the next one.
    pub(crate) fn tick(&mut self, now: Instant, session: u64) -> Option<Duration> {
        if self.triggers.is_empty() {
            return None;
        }
        self.running.retain(|_, handle| !handle.is_finished());
        let mut next: Option<Duration> = None;
        for trigger in &self.triggers {
            let at = match self.due.get_mut(&trigger.id) {
                Some(at) if *at > now => *at,
                due => {
                    let at = now + trigger.every;
                    match due {
                        Some(due) => *due = at,
                        None => {
                            self.due.insert(trigger.id.clone(), at);
                        }
                    }
                    if !self.running.contains_key(&trigger.id) {
                        self.running.insert(
                            trigger.id.clone(),
                            self.poller.spawn(trigger.clone(), session),
                        );
                    }
                    at
                }
            };
            let wait = at.saturating_duration_since(now);
            next = Some(next.map_or(wait, |next| next.min(wait)));
        }
        next
    }
}

impl Poller {
    fn spawn(self: &Arc<Poller>, trigger: Trigger, session: u64) -> JoinHandle<()> {
        let poller = Arc::clone(self);
        thread::spawn(move || poller.poll(&trigger, session))
    }

    fn poll(&self, trigger: &Trigger, session: u64) {
        let record = TriggerRecord::read(&self.dir, &trigger.id);
        let now = SystemClock.millis();
        let base = record.fired_in(session);
        let next = match self.fetch(trigger) {
            Ok(events) => {
                let (fresh, seen) = match trigger.source {
                    Source::Command => trigger::sift_latest(record.seen.as_deref(), events),
                    Source::GithubPrReview | Source::GithubPrStatus | Source::NotionAssigned => {
                        trigger::sift(record.seen.as_deref(), events)
                    }
                };
                let fired = self.fire(trigger, &fresh, now);
                let failures: BTreeMap<&String, &String> = fired
                    .iter()
                    .filter_map(|(id, result)| result.as_ref().err().map(|error| (id, error)))
                    .collect();
                let posted = fresh.len() - failures.len();
                tracing::info!(trigger = %trigger.id, posted, "trigger polled");
                TriggerRecord {
                    seen: Some(
                        seen.into_iter()
                            .filter(|id| !failures.contains_key(id))
                            .collect(),
                    ),
                    last_run_ms: Some(now),
                    last_error: failures.values().next().map(|error| (*error).clone()),
                    fired: base + u64::try_from(posted).unwrap_or(u64::MAX),
                    fired_since: session,
                    events: fresh
                        .iter()
                        .filter_map(|event| {
                            fired
                                .get(&event.id)?
                                .as_ref()
                                .ok()
                                .map(|target| FiredEvent {
                                    at_ms: now,
                                    title: event.fields.get("title").cloned().unwrap_or_default(),
                                    target: target.clone(),
                                })
                        })
                        .chain(record.events)
                        .take(FIRED_EVENTS)
                        .collect(),
                    ..record
                }
            }
            Err(error) => {
                tracing::warn!(trigger = %trigger.id, "trigger poll failed: {error}");
                TriggerRecord {
                    last_run_ms: Some(now),
                    last_error: Some(error),
                    fired: base,
                    fired_since: session,
                    ..record
                }
            }
        };
        if let Err(error) = next.write(&self.dir, &trigger.id) {
            tracing::warn!(trigger = %trigger.id, "{error}");
        }
    }

    fn fetch(&self, trigger: &Trigger) -> Result<Vec<Event>, String> {
        match trigger.source {
            Source::GithubPrReview => self
                .setup
                .session
                .gh
                .pr_activity(&self.setup.session.root)
                .map_err(|error| error.to_string()),
            Source::GithubPrStatus => self
                .setup
                .session
                .gh
                .pr_status(&self.setup.session.root)
                .map_err(|error| error.to_string())
                .and_then(|events| self.add_tabs(events)),
            Source::NotionAssigned => self.fetch_notion(),
            Source::Command => self.fetch_command(
                trigger.command.as_deref().unwrap_or_default(),
                trigger.every,
            ),
        }
    }

    fn add_tabs(&self, events: Vec<Event>) -> Result<Vec<Event>, String> {
        if events.is_empty() {
            return Ok(events);
        }
        let ctx = self
            .setup
            .session
            .ctx()
            .map_err(|failure| failure.message)?;
        let state = ctx.state().map_err(|failure| failure.message)?;
        let entries = ctx
            .git
            .worktrees(&ctx.root)
            .map_err(|error| error.to_string())?;
        Ok(events
            .into_iter()
            .map(|event| {
                let branch = event.fields.get("branch").cloned().unwrap_or_default();
                let tab = Self::find_owner(&state, Self::find_worktree(&entries, &branch))
                    .map(|tab| tab.slug.clone());
                trigger::add_tab(event, tab.as_deref())
            })
            .collect())
    }

    fn find_worktree<'a>(entries: &'a [WorktreeEntry], branch: &str) -> Option<&'a Path> {
        entries
            .iter()
            .find(|entry| !entry.prunable && entry.branch.as_deref() == Some(branch))
            .map(|entry| entry.path.as_path())
    }

    /// An in-place tab works in the main checkout: it owns no branch, so never a PR.
    fn find_owner<'a>(state: &'a State, worktree: Option<&Path>) -> Option<&'a RexompTab> {
        worktree.and_then(|path| {
            state.rexomp_tabs.iter().find(|tab| {
                tab.status == RexompTabStatus::Active
                    && !tab.in_place
                    && Path::new(&tab.worktree) == path
            })
        })
    }

    fn fetch_command(&self, command: &str, deadline: Duration) -> Result<Vec<Event>, String> {
        System
            .run(
                &Cmd::new("sh", deadline)
                    .args(["-c", command])
                    .cwd(&self.setup.session.root),
            )
            .map(|output| {
                vec![trigger::build_command_event(
                    command,
                    output.code,
                    &output.stdout,
                    &hash_output(&output.stdout),
                )]
            })
            .map_err(|error| error.to_string())
    }

    fn fetch_notion(&self) -> Result<Vec<Event>, String> {
        let sources: Vec<String> = self
            .plugins
            .sources(ISSUES)?
            .into_iter()
            .filter(|id| id.starts_with(NOTION_PREFIX))
            .collect();
        if sources.is_empty() {
            return Err(
                "no Notion source: set plugins.issues.notion.<id>.database and .filter".to_owned(),
            );
        }
        sources
            .iter()
            .map(|source| {
                self.plugins
                    .fetch(ISSUES, source)
                    .map(|value| to_tickets(source, &value))
            })
            .collect::<Result<Vec<_>, String>>()
            .map(|tickets| tickets.into_iter().flatten().collect())
    }

    fn fire(
        &self,
        trigger: &Trigger,
        events: &[Event],
        now: u64,
    ) -> BTreeMap<String, Result<String, String>> {
        match &trigger.action {
            Action::Notify => self.post(trigger, events, now),
            Action::Spawn(spawn) => events
                .iter()
                .map(|event| {
                    let fired = match trigger.source {
                        Source::GithubPrReview => self.review_event(trigger, spawn, event),
                        Source::GithubPrStatus | Source::NotionAssigned | Source::Command => {
                            self.spawn_event(trigger, spawn, event)
                        }
                    };
                    (event.id.clone(), fired)
                })
                .collect(),
        }
    }

    fn post(
        &self,
        trigger: &Trigger,
        events: &[Event],
        now: u64,
    ) -> BTreeMap<String, Result<String, String>> {
        events
            .iter()
            .scan(None, |floor, event| {
                let id = OpId::next(now, fastrand::u128(..), *floor);
                *floor = Some(id);
                Some((event, id))
            })
            .map(|(event, id)| {
                let message = item(trigger, id, trigger::message(trigger, event), &event.url);
                (
                    event.id.clone(),
                    Inbox::post(&self.dir, &message)
                        .map(|_| MASTER.to_owned())
                        .map_err(|error| format!("inbox: {error}")),
                )
            })
            .collect()
    }

    fn review_event(
        &self,
        trigger: &Trigger,
        spawn: &SpawnTemplates,
        event: &Event,
    ) -> Result<String, String> {
        let fail = |message: String| format!("trigger agent: {message}");
        let ctx = self
            .setup
            .session
            .ctx()
            .map_err(|failure| fail(failure.message))?;
        let state = ctx.state().map_err(|failure| fail(failure.message))?;
        let branch = event
            .fields
            .get("branch")
            .map(String::as_str)
            .unwrap_or_default();
        let entries = ctx
            .git
            .worktrees(&ctx.root)
            .map_err(|error| fail(error.to_string()))?;
        let worktree: Option<PathBuf> =
            Self::find_worktree(&entries, branch).map(Path::to_path_buf);
        let owner = Self::find_owner(&state, worktree.as_deref());
        if let Some(tab) = owner {
            let id = OpId::next(ctx.now(), fastrand::u128(..), None);
            let message = item(trigger, id, trigger::message(trigger, event), &event.url);
            return Inbox::post_to(&self.dir, &InboxTarget::Tab(tab.slug.clone()), &message)
                .map(|_| tab.slug.clone())
                .map_err(|error| format!("inbox: {error}"));
        }
        let block = Self::master_block(&state)
            .ok_or_else(|| fail("no master to open the trigger agent in".to_owned()))?;
        let agent = self
            .setup
            .session
            .current_agent(TRIGGER)
            .map_err(|failure| fail(failure.message))?;
        let label = format!(
            "Trigger agent: {}",
            event.fields.get("title").map_or("", String::as_str)
        );
        let text = trigger::build_request(spawn, event, worktree.as_deref());
        let args: Vec<String> = worktree
            .iter()
            .flat_map(|path| ["--cwd".to_owned(), path.display().to_string()])
            .chain(["--trigger".to_owned(), trigger.id.clone()])
            .chain(agent.args())
            .collect();
        AgentPane::open(&ctx, &block, TRIGGER, &label, &text, &args)
            .map_err(|failure| fail(failure.message))?;
        if worktree.is_none() {
            let id = OpId::next(ctx.now(), fastrand::u128(..), None);
            let text = trigger::missing_worktree(trigger, event);
            let message = item(trigger, id, text, &event.url);
            Inbox::post(&self.dir, &message).map_err(|error| format!("inbox: {error}"))?;
        }
        Ok(PANE.to_owned())
    }

    fn master_block(state: &State) -> Option<String> {
        state
            .masters
            .iter()
            .max_by_key(|master| master.last_active_at)
            .map(|master| master.block.clone())
    }

    fn spawn_event(
        &self,
        trigger: &Trigger,
        spawn: &SpawnTemplates,
        event: &Event,
    ) -> Result<String, String> {
        let session = &self.setup.session;
        let base = session
            .ctx()
            .map_err(|failure| format!("spawn: {}", failure.message))?;
        let state = base
            .state()
            .map_err(|failure| format!("spawn: {}", failure.message))?;
        let slug = trigger::build_slug(trigger, event, |slug| {
            state.rexomp_tabs.iter().any(|tab| tab.slug == slug)
        });
        let fail = |message: String| format!("spawn {slug}: {message}");
        let block = Self::master_block(&state)
            .ok_or_else(|| fail("no master to open the rexompTab in".to_owned()))?;
        let start = session
            .current_start(REXOMP_TAB)
            .map_err(|failure| fail(failure.message))?;
        let drafts = session.dir.path().join(DRAFTS);
        let brief = drafts.join(format!("{slug}.md"));
        fs::create_dir_all(&drafts)
            .and_then(|()| fs::write(&brief, trigger::build_brief(spawn, event)))
            .map_err(|error| fail(format!("{}: {error}", brief.display())))?;
        let ctx = Ctx {
            client: ClientInfo {
                role: None,
                block: Some(block.clone()),
                ..base.client
            },
            env: Env {
                rex_block: Some(block),
                role: None,
                slug: None,
                ask: None,
                trigger: None,
                ..base.env
            },
            ..base
        };
        let kind = spawn
            .kind
            .as_ref()
            .map(|kind| trigger::render(kind, &event.fields));
        let title = spawn
            .title
            .as_ref()
            .map(|title| trigger::render(title, &event.fields));
        let issue = Some(event.url.as_str()).filter(|url| !url.is_empty());
        session
            .spawn(
                &ctx,
                &Spawn {
                    slug: &slug,
                    brief: &brief,
                    hand_over: &Ok,
                    branch: None,
                    kind: kind.as_deref(),
                    title: title.as_deref(),
                    start,
                    issue,
                    base: None,
                    parent: false,
                    yes: false,
                },
                &mut Log,
            )
            .map_err(|failure| fail(failure.message))?;
        Ok(slug)
    }
}

fn item(trigger: &Trigger, id: OpId, text: String, url: &str) -> InboxMessage {
    InboxMessage {
        id: id.to_string(),
        kind: MessageKind::Item,
        from: format!("trigger:{}", trigger.id),
        text,
        reference: Some(url.to_owned()).filter(|url| !url.is_empty()),
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn to_tickets(source: &str, value: &Value) -> Vec<Event> {
    let name = source.trim_start_matches(NOTION_PREFIX);
    value["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let url = item["url"]
                .as_str()
                .filter(|url| !url.is_empty())?
                .to_owned();
            let (title, reference) = (text(&item["title"]), text(&item["ref"]));
            let summary = if reference.is_empty() {
                format!("new ticket \"{title}\"")
            } else {
                format!("new ticket {reference} \"{title}\"")
            };
            let fields = [
                ("id", reference),
                ("title", title),
                ("url", url.clone()),
                ("source", name.to_owned()),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect();
            Some(Event {
                id: url.clone(),
                url,
                summary,
                fields,
            })
        })
        .collect()
}
