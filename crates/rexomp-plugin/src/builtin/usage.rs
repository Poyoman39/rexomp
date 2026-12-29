//! Built-in `usage`: provider meters from `omp usage --json` and from the CLIs of the agents in
//! use; `claude` keeps eclips' meters (Spec §7.3).

use std::collections::HashMap;
use std::thread;
use std::time::Duration;

use rexomp_exec::{Cmd, Runner, System};
use serde_json::{Value, json};

use crate::api::{Context, Plugin, PluginError, method};
use crate::manifest::Manifest;

mod direct;

use direct::{Answer, Cli};

pub const MANIFEST: &str = r#"
name = "usage"
version = "1"
api = 1
description = "Provider usage meters from omp and the agents in use"
contributes = ["data"]
"#;

/// Used unless `plugins.usage.timeout_ms` is set.
const TIMEOUT: Duration = Duration::from_secs(20);

pub struct Usage {
    manifest: Manifest,
    deadline: Duration,
    /// The CLIs asked besides omp.
    direct: Vec<Cli>,
}

enum Card<'a> {
    Report(&'a Value),
    Unavailable(Cli),
}

impl Usage {
    pub fn new(manifest: Manifest, ctx: &Context, config: &Value) -> Usage {
        Usage {
            manifest,
            direct: Cli::ALL
                .into_iter()
                .filter(|cli| ctx.agents.contains(&cli.agent()))
                .collect(),
            deadline: config["timeout_ms"]
                .as_u64()
                .map_or(TIMEOUT, Duration::from_millis),
        }
    }

    fn omp_usage(&self, runner: &dyn Runner, args: &[&str]) -> Result<Value, String> {
        let out = runner
            .run(&Cmd::new("omp", self.deadline).args(args))
            .map_err(|e| e.to_string())?;
        if !out.success() {
            return Err(format!("omp usage: {}", out.stderr.trim()));
        }
        serde_json::from_str(&out.stdout).map_err(|e| format!("omp usage: {e}"))
    }

    fn claude(&self, runner: &dyn Runner) -> Result<Value, String> {
        self.omp_usage(runner, &["usage", "--json", "-p", "anthropic"])
            .map(|value| Self::meters(&value))
    }

    fn all(&self, runner: &dyn Runner) -> Result<Value, String> {
        let (omp, direct) = thread::scope(|scope| {
            let asked: Vec<_> = self
                .direct
                .iter()
                .map(|cli| (*cli, scope.spawn(|| cli.ask(runner, self.deadline))))
                .collect();
            let omp = self.omp_usage(runner, &["usage", "--json"]);
            let direct: Vec<(Cli, Answer)> = asked
                .into_iter()
                .map(|(cli, answer)| (cli, answer.join().unwrap_or(Answer::Unavailable)))
                .collect();
            (omp, direct)
        });
        let (value, failure) = match omp {
            Ok(value) => (value, None),
            Err(error) => (Value::Null, Some(error)),
        };
        let cards = Self::cards(&direct, &value);
        match failure {
            Some(error) if cards.is_empty() => Err(error),
            _ => Ok(Self::draw(&cards)),
        }
    }

    /// The cards of the CLIs asked directly, each followed by omp's other accounts of the same
    /// provider, then omp's other providers.
    fn cards<'a>(direct: &'a [(Cli, Answer)], omp: &'a Value) -> Vec<Card<'a>> {
        let reports: &[Value] = omp["reports"].as_array().map_or(&[], Vec::as_slice);
        let mut cards = Vec::new();
        for (cli, answer) in direct {
            let theirs = || reports.iter().filter(|r| r["provider"] == cli.provider());
            let kept = |report: &Value| match answer {
                Answer::Report(direct) => !same_account(direct, report, theirs().count()),
                Answer::NoQuota | Answer::Unavailable => true,
            };
            let before = cards.len();
            if let Answer::Report(report) = answer {
                cards.push(Card::Report(report));
            }
            cards.extend(
                theirs()
                    .filter(|r| has_limits(r) && kept(r))
                    .map(Card::Report),
            );
            if cards.len() == before && *answer == Answer::Unavailable {
                cards.push(Card::Unavailable(*cli));
            }
        }
        let is_direct = |r: &Value| {
            direct
                .iter()
                .any(|(cli, _)| r["provider"] == cli.provider())
        };
        cards.extend(
            reports
                .iter()
                .filter(|r| has_limits(r) && !is_direct(r))
                .map(Card::Report),
        );
        cards
    }

    fn draw(cards: &[Card<'_>]) -> Value {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for card in cards {
            let Card::Report(report) = card else {
                continue;
            };
            *counts
                .entry(report["provider"].as_str().unwrap_or_default())
                .or_default() += 1;
        }
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let mut items = Vec::new();
        for card in cards {
            let report = match card {
                Card::Report(report) => report,
                Card::Unavailable(cli) => {
                    items.push(json!({
                        "card": format!("{}#0", cli.provider()),
                        "provider": provider_name(cli.provider()),
                        "status": "unavailable",
                    }));
                    continue;
                }
            };
            let id = report["provider"].as_str().unwrap_or_default();
            let idx = seen.entry(id).or_default();
            let card = format!("{id}#{idx}");
            *idx += 1;
            let provider = provider_name(id);
            let meta = &report["metadata"];
            let account = (counts[id] > 1).then(|| account(meta)).flatten();
            let limit_reached = meta["limitReached"].as_bool() == Some(true);
            for limit in report["limits"].as_array().into_iter().flatten() {
                let pct = limit["amount"]["usedFraction"]
                    .as_f64()
                    .map_or(0.0, |f| (f * 100.0).clamp(0.0, 100.0));
                let status = match limit["status"].as_str() {
                    _ if limit_reached || pct >= 100.0 => "error",
                    Some("exhausted" | "limit_reached" | "error") => "error",
                    Some("warning") => "warning",
                    _ if pct >= 80.0 => "warning",
                    _ => "ok",
                };
                let mut item = json!({
                    "card": card,
                    "provider": provider,
                    "status": status,
                    "label": limit["label"].as_str().unwrap_or_default(),
                    "pct": pct,
                    "resets_at": resets_at_ms(&limit["window"]["resetsAt"]),
                });
                if let Some(account) = &account {
                    item["account"] = json!(account);
                }
                items.push(item);
            }
        }
        json!({ "shape": "records", "items": items })
    }

    pub fn meters(value: &Value) -> Value {
        let report = value["reports"]
            .as_array()
            .and_then(|r| r.first())
            .cloned()
            .unwrap_or(Value::Null);
        let meta = &report["metadata"];
        let email = meta["email"].as_str().unwrap_or_default();
        let short: String = email.chars().take(2).collect();
        let plan = meta["subscriptionPlan"].as_str().unwrap_or_default();
        let resets = report["resetCredits"]["availableCount"]
            .as_u64()
            .unwrap_or(0);
        let mut account = format!("{short}… · {plan}");
        if resets > 0 {
            account.push_str(&format!(
                " · {resets} reset{} available",
                if resets == 1 { "" } else { "s" }
            ));
        }
        let items: Vec<Value> = report["limits"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|limit| {
                let label = match limit["label"].as_str().unwrap_or_default() {
                    "Claude 5 Hour" => "Session 5h".to_owned(),
                    "Claude 7 Day" => "Week all".to_owned(),
                    other => match other
                        .strip_prefix("Claude 7 Day (")
                        .and_then(|l| l.strip_suffix(')'))
                    {
                        Some(model) => format!("Week {model}"),
                        None => other.strip_prefix("Claude ").unwrap_or(other).to_owned(),
                    },
                };
                let resets_at = resets_at_ms(&limit["window"]["resetsAt"]);
                let pct = limit["amount"]["usedFraction"]
                    .as_f64()
                    .map_or(0.0, |f| f * 100.0);
                json!({ "label": label, "pct": pct, "resets_at": resets_at })
            })
            .collect();
        json!({ "shape": "records", "items": items, "meta": { "account": account } })
    }
}

fn has_limits(report: &Value) -> bool {
    report["limits"].as_array().is_some_and(|l| !l.is_empty())
}

/// Without both emails, the same account only when omp knows a single one of that provider.
fn same_account(direct: &Value, omp: &Value, omp_reports: usize) -> bool {
    let email = |report: &Value| {
        report["metadata"]["email"]
            .as_str()
            .filter(|email| !email.is_empty())
            .map(str::to_lowercase)
    };
    match (email(direct), email(omp)) {
        (Some(direct), Some(omp)) => direct == omp,
        _ => omp_reports == 1,
    }
}

/// Seconds or milliseconds, depending on the omp version.
fn resets_at_ms(value: &Value) -> Option<u64> {
    value.as_f64().map(|t| {
        if t < 1e12 {
            (t * 1000.0) as u64
        } else {
            t as u64
        }
    })
}

fn account(meta: &Value) -> Option<String> {
    let email = meta["email"].as_str().unwrap_or_default();
    let email =
        (!email.is_empty()).then(|| format!("{}…", email.chars().take(2).collect::<String>()));
    let plan = [&meta["subscriptionPlan"], &meta["planType"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|p| !p.is_empty())
        .map(str::to_owned);
    let parts: Vec<String> = email.into_iter().chain(plan).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn provider_name(id: &str) -> String {
    let known = match id {
        "anthropic" => "Anthropic",
        "openai-codex" => "OpenAI Codex",
        "google-ai-ultra" => "Google AI Ultra",
        "github-copilot" => "GitHub Copilot",
        "xai" | "xai-oauth" => "xAI",
        "minimax" | "minimax-code" => "MiniMax",
        "opencode-go" => "OpenCode Go",
        "alibaba" | "alibaba-token-plan" => "Alibaba",
        "kimi" => "Kimi",
        "zai" => "Z.ai",
        "clinepass" | "cline-pass" => "Cline Pass",
        _ => return capitalized(id),
    };
    known.to_owned()
}

/// `max_20x` as `Max 20x`.
fn capitalized(id: &str) -> String {
    id.split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Plugin for Usage {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn call(&self, method: &str, params: Value, _: Duration) -> Result<Value, PluginError> {
        match (method, params["source"].as_str()) {
            (method::DATA_LIST, _) => Ok(json!({ "sources": [
                { "id": "all", "shape": "meters", "refresh_every": "10m" },
                { "id": "claude", "shape": "meters", "refresh_every": "10m" },
            ] })),
            (method::DATA_FETCH, Some("all")) => self
                .all(&System)
                .map_err(|e| PluginError::failed("usage", e)),
            (method::DATA_FETCH, Some("claude")) => self
                .claude(&System)
                .map_err(|e| PluginError::failed("usage", e)),
            (other, _) => Err(PluginError::unsupported("usage", other)),
        }
    }
}

#[cfg(test)]
mod tests;
