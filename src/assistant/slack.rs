use super::{Item, Source};
use crate::Result;
use crate::config;
use reqwest::blocking::Client;
use serde::Deserialize;
use std::time::Duration;

const API: &str = "https://slack.com/api/search.messages";

#[derive(Deserialize)]
struct Response {
    ok: bool,
    error: Option<String>,
    needed: Option<String>,
    messages: Option<Messages>,
}

#[derive(Deserialize)]
struct Messages {
    #[serde(default)]
    matches: Vec<Match>,
}

#[derive(Deserialize)]
struct Match {
    ts: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    permalink: String,
    username: Option<String>,
    user: Option<String>,
    channel: Option<Channel>,
}

#[derive(Deserialize)]
struct Channel {
    name: Option<String>,
}

pub struct Mentions {
    slack: config::Slack,
}

impl Mentions {
    pub fn new(slack: config::Slack) -> Mentions {
        Mentions { slack }
    }
}

fn line(found: Match) -> Item {
    let text: String = found
        .text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect();
    Item {
        line: format!(
            "[assistant] Slack mention from {} in #{}: {text} {}",
            found
                .username
                .or(found.user)
                .unwrap_or_else(|| "someone".to_owned()),
            found
                .channel
                .and_then(|channel| channel.name)
                .unwrap_or_else(|| "a direct message".to_owned()),
            found.permalink
        ),
        id: found.ts,
    }
}

impl Source for Mentions {
    fn name(&self) -> &'static str {
        "slack"
    }

    fn every(&self) -> Duration {
        Duration::from_secs(config::tuning().assistant.slack_seconds)
    }

    fn poll(&mut self) -> Result<Vec<Item>> {
        let response = Client::builder()
            .timeout(Duration::from_secs(10))
            .build()?
            .get(format!(
                "{API}?query=%3C%40{}%3E&sort=timestamp&sort_dir=desc&count=20",
                self.slack.user
            ))
            .bearer_auth(&self.slack.token)
            .send()?;
        if !response.status().is_success() {
            return Err(format!("Slack answered HTTP {}", response.status()).into());
        }
        let body: Response = response.json()?;
        if !body.ok {
            return Err(match (body.error.as_deref(), body.needed) {
                (Some("missing_scope"), needed) => format!(
                    "Slack token lacks the `{}` user scope",
                    needed.unwrap_or_else(|| "search:read".to_owned())
                ),
                (Some(error @ ("invalid_auth" | "not_authed" | "token_revoked")), _) => {
                    format!("Slack rejected the token ({error})")
                }
                (error, _) => format!("Slack error: {}", error.unwrap_or("unknown")),
            }
            .into());
        }
        Ok(body
            .messages
            .map(|messages| messages.matches.into_iter().map(line).collect())
            .unwrap_or_default())
    }
}
