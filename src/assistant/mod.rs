#[cfg(debug_assertions)]
mod fake;
mod notion;
mod seen;
mod slack;

use crate::config::{self, Notion};
use crate::{Result, rex, worktree};
use seen::Seen;
use std::iter;
use std::time::{Duration, Instant};

pub struct Item {
    pub id: String,
    pub line: String,
}

pub trait Source: Send {
    fn name(&self) -> &'static str;
    fn every(&self) -> Duration;
    fn poll(&mut self) -> Result<Vec<Item>>;
}

struct Watcher {
    source: Box<dyn Source>,
    polled: Option<Instant>,
}

pub struct Assistant {
    watchers: Vec<Watcher>,
    seen: Seen,
    max_prepared: usize,
    pub events: Vec<String>,
}

#[cfg(debug_assertions)]
fn fake() -> Option<Box<dyn Source>> {
    std::env::var("REXOMP_ASSISTANT_FAKE_EVENT")
        .ok()
        .map(|line| Box::new(fake::Fake::new(line)) as Box<dyn Source>)
}

#[cfg(not(debug_assertions))]
fn fake() -> Option<Box<dyn Source>> {
    None
}

pub fn new(config: &config::Assistant, notion: Option<&Notion>) -> Result<Option<Assistant>> {
    let watchers: Vec<Watcher> = [
        config
            .notion
            .as_ref()
            .zip(notion.filter(|notion| !notion.is_off()))
            .map(|(_, notion)| Box::new(notion::Tickets::new(notion.clone())) as Box<dyn Source>),
        config
            .slack
            .clone()
            .map(|slack| Box::new(slack::Mentions::new(slack)) as Box<dyn Source>),
        fake(),
    ]
    .into_iter()
    .flatten()
    .map(|source| Watcher {
        source,
        polled: None,
    })
    .collect();
    if watchers.is_empty() {
        return Ok(None);
    }
    Ok(Some(Assistant {
        watchers,
        seen: Seen::load()?,
        max_prepared: config.max_prepared(),
        events: Vec::new(),
    }))
}

fn deliver(line: &str) -> Result<()> {
    rex::send(
        &rex::director()?
            .ok_or("no Director pane in this Rex session")?
            .block_id,
        line,
    )
}

impl Assistant {
    fn poll(&mut self, index: usize) -> Result<Vec<String>> {
        let watcher = &mut self.watchers[index];
        watcher.polled = Some(Instant::now());
        let name = watcher.source.name();
        let items = watcher.source.poll()?;
        if !self.seen.knows(name) {
            self.seen.add(name, items.into_iter().map(|item| item.id))?;
            return Ok(Vec::new());
        }
        let fresh: Vec<Item> = items
            .into_iter()
            .filter(|item| !self.seen.contains(name, &item.id))
            .collect();
        self.seen
            .add(name, fresh.iter().map(|item| item.id.clone()))?;
        Ok(fresh.into_iter().map(|item| item.line).collect())
    }

    pub fn tick(&mut self) -> Vec<String> {
        let due: Vec<usize> = self
            .watchers
            .iter()
            .enumerate()
            .filter(|(_, watcher)| {
                watcher
                    .polled
                    .is_none_or(|polled| polled.elapsed() >= watcher.source.every())
            })
            .map(|(index, _)| index)
            .collect();
        due.into_iter()
            .flat_map(|index| {
                let name = self.watchers[index].source.name();
                self.poll(index).map_or_else(
                    |error| vec![Err(format!("Assistant ({name}): {error}"))],
                    |lines| lines.into_iter().map(Ok).collect(),
                )
            })
            .collect::<Vec<_>>()
            .into_iter()
            .filter_map(|result| match result {
                Ok(line) => {
                    let line = format!(
                        "{line} (prepared worktrees: {}/{})",
                        worktree::prepared_count().unwrap_or(0),
                        self.max_prepared
                    );
                    let delivered = deliver(&line)
                        .err()
                        .map(|error| format!("Assistant: {error}"));
                    self.events = iter::once(line)
                        .chain(self.events.drain(..))
                        .take(5)
                        .collect();
                    delivered
                }
                Err(error) => Some(error),
            })
            .collect()
    }
}
