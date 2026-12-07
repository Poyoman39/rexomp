use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rexomp_config::triggers::TriggerFiles;
use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::trigger::{self, Event, Source, Trigger};
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::inbox::Inbox;
use rexomp_store::paths::StateDir;
use rexomp_store::triggers::{FIRED_EVENTS, FiredEvent, TriggerRecord};
use serde_json::Value;

use crate::plugins::Hosting;
use crate::session::Session;

const ISSUES: &str = "issues";
const NOTION_PREFIX: &str = "notion.";

pub struct TriggerSetup {
    pub files: TriggerFiles,
    pub session: Session,
}

struct Poller {
    setup: Arc<TriggerSetup>,
    dir: StateDir,
    plugins: Arc<Hosting>,
}

pub struct Scheduler {
    poller: Arc<Poller>,
    triggers: Vec<Trigger>,
    due: BTreeMap<String, Instant>,
    running: BTreeMap<String, JoinHandle<()>>,
}

impl Scheduler {
    pub fn new(setup: TriggerSetup, dir: StateDir, plugins: Arc<Hosting>) -> Scheduler {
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

    pub fn root(&self) -> &Path {
        self.poller.setup.files.root()
    }

    pub fn reload(&mut self) {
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
    pub fn tick(&mut self, now: Instant, session: u64) -> Option<Duration> {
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
        let next = match self.fetch(trigger.source) {
            Ok(events) => {
                let (fresh, seen) = trigger::sift(record.seen.as_deref(), events);
                let failures = self.post(trigger, &fresh, now);
                let posted = fresh.len() - failures.len();
                tracing::info!(trigger = %trigger.id, posted, "trigger polled");
                TriggerRecord {
                    seen: Some(
                        seen.into_iter()
                            .filter(|id| !failures.contains_key(id))
                            .collect(),
                    ),
                    last_run_ms: Some(now),
                    last_error: failures
                        .values()
                        .next()
                        .map(|error| format!("inbox: {error}")),
                    fired: base + u64::try_from(posted).unwrap_or(u64::MAX),
                    fired_since: session,
                    events: fresh
                        .iter()
                        .filter(|event| !failures.contains_key(&event.id))
                        .map(|event| FiredEvent {
                            at_ms: now,
                            title: event.fields.get("title").cloned().unwrap_or_default(),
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

    fn fetch(&self, source: Source) -> Result<Vec<Event>, String> {
        match source {
            Source::GithubPrReview => self
                .setup
                .session
                .gh
                .pr_activity(&self.setup.session.root)
                .map_err(|error| error.to_string()),
            Source::NotionAssigned => self.fetch_notion(),
        }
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

    fn post(&self, trigger: &Trigger, events: &[Event], now: u64) -> BTreeMap<String, String> {
        events
            .iter()
            .scan(None, |floor, event| {
                let id = OpId::next(now, fastrand::u128(..), *floor);
                *floor = Some(id);
                Some((event, id))
            })
            .filter_map(|(event, id)| {
                let message = InboxMessage {
                    id: id.to_string(),
                    kind: MessageKind::Item,
                    from: format!("trigger:{}", trigger.id),
                    text: trigger::message(trigger, event),
                    reference: Some(event.url.clone()).filter(|url| !url.is_empty()),
                };
                Inbox::post(&self.dir, &message)
                    .err()
                    .map(|error| (event.id.clone(), error.to_string()))
            })
            .collect()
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
