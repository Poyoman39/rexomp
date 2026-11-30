use super::{Item, Source};
use crate::Result;
use std::time::Duration;

pub struct Fake {
    line: String,
    polls: usize,
}

impl Fake {
    pub fn new(line: String) -> Fake {
        Fake { line, polls: 0 }
    }
}

impl Source for Fake {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn every(&self) -> Duration {
        Duration::from_secs(2)
    }

    fn poll(&mut self) -> Result<Vec<Item>> {
        self.polls += 1;
        Ok((self.polls > 1)
            .then(|| Item {
                id: "fake-event".to_owned(),
                line: format!("[assistant] {}", self.line),
            })
            .into_iter()
            .collect())
    }
}
