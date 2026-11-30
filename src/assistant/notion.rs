use super::{Item, Source};
use crate::config::Notion;
use crate::{Result, notion};
use std::time::Duration;

pub struct Tickets {
    notion: Notion,
}

impl Tickets {
    pub fn new(notion: Notion) -> Tickets {
        Tickets { notion }
    }
}

impl Source for Tickets {
    fn name(&self) -> &'static str {
        "notion"
    }

    fn every(&self) -> Duration {
        Duration::from_secs(crate::config::tuning().assistant.notion_seconds)
    }

    fn poll(&mut self) -> Result<Vec<Item>> {
        Ok(notion::tickets(&self.notion)
            .into_iter()
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .map(|ticket| Item {
                line: format!(
                    "[assistant] New Notion ticket: {} {}",
                    ticket.title, ticket.url
                ),
                id: ticket.id,
            })
            .collect())
    }
}
