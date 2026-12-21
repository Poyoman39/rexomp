//! Built-in `usage`: `omp usage --json` as provider meters; `claude` keeps eclips' meters (Spec §7.3).

use std::collections::HashMap;
use std::time::Duration;

use rexomp_exec::{Cmd, Runner, System};
use serde_json::{Value, json};

use crate::api::{Plugin, PluginError, method};
use crate::manifest::Manifest;

pub const MANIFEST: &str = r#"
name = "usage"
version = "1"
api = 1
description = "Provider usage meters from omp usage"
contributes = ["data"]
"#;

/// Used unless `plugins.usage.timeout_ms` is set.
const OMP_TIMEOUT: Duration = Duration::from_secs(20);

pub struct Usage {
    manifest: Manifest,
    deadline: Duration,
}

impl Usage {
    pub fn new(manifest: Manifest, config: &Value) -> Usage {
        Usage {
            manifest,
            deadline: config["timeout_ms"]
                .as_u64()
                .map_or(OMP_TIMEOUT, Duration::from_millis),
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
        self.omp_usage(runner, &["usage", "--json"])
            .map(|value| Self::all_meters(&value))
    }

    pub fn all_meters(value: &Value) -> Value {
        let reports: Vec<&Value> = value["reports"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["limits"].as_array().is_some_and(|l| !l.is_empty()))
            .collect();
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for report in &reports {
            *counts
                .entry(report["provider"].as_str().unwrap_or_default())
                .or_default() += 1;
        }
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let mut items = Vec::new();
        for report in reports {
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
        _ => {
            return id
                .split(['-', '_'])
                .filter(|w| !w.is_empty())
                .map(|w| {
                    let mut chars = w.chars();
                    chars
                        .next()
                        .map(|c| c.to_uppercase().chain(chars).collect::<String>())
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join(" ");
        }
    };
    known.to_owned()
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
mod tests {
    use super::*;

    #[test]
    fn omp_usage_becomes_eclips_meters() {
        let value = json!({ "reports": [{
            "metadata": { "email": "jonas@x", "subscriptionPlan": "max" },
            "resetCredits": { "availableCount": 2 },
            "limits": [
                { "label": "Claude 5 Hour", "amount": { "usedFraction": 0.25 }, "window": { "resetsAt": 1_700_000_000 } },
                { "label": "Claude 7 Day (Opus)", "amount": { "usedFraction": 0.5 }, "window": {} },
            ] }] });
        let data = Usage::meters(&value);
        assert_eq!(data["meta"]["account"], "jo… · max · 2 resets available");
        assert_eq!(
            data["items"][0],
            json!({ "label": "Session 5h", "pct": 25.0, "resets_at": 1_700_000_000_000_u64 })
        );
        assert_eq!(data["items"][1]["label"], "Week Opus");
    }

    fn limit(label: &str, used: f64, status: &str, resets_at: Value) -> Value {
        json!({ "label": label, "status": status, "amount": { "usedFraction": used }, "window": { "resetsAt": resets_at } })
    }

    #[test]
    fn single_account_providers_become_cards_without_account() {
        let value = json!({ "reports": [
            { "provider": "anthropic", "metadata": { "email": "jonas@x", "subscriptionPlan": "max" },
              "limits": [limit("Claude 7 Day", 0.06, "ok", json!(1_798_110_000_000_u64)), limit("Claude 7 Day (Fable)", 0.04, "ok", json!(null))] },
            { "provider": "openai-codex", "metadata": { "email": "jonas@x", "planType": "pro" },
              "limits": [limit("7 days", 0.05, "ok", json!(1_798_412_457_u64))] },
            { "provider": "google-ai-ultra", "metadata": {}, "limits": [limit("Monthly allowance", 0.008, "ok", json!(null))] },
            { "provider": "some_new-provider", "metadata": {}, "limits": [limit("Daily", 0.5, "ok", json!(null))] },
        ] });
        let items = Usage::all_meters(&value)["items"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(
            items[0],
            json!({ "card": "anthropic#0", "provider": "Anthropic", "status": "ok", "label": "Claude 7 Day", "pct": 6.0, "resets_at": 1_798_110_000_000_u64 })
        );
        assert_eq!(items[1]["card"], "anthropic#0");
        assert_eq!(items[1]["label"], "Claude 7 Day (Fable)");
        assert_eq!(items[1]["resets_at"], Value::Null);
        assert_eq!(items[2]["provider"], "OpenAI Codex");
        assert_eq!(items[2]["resets_at"], 1_798_412_457_000_u64);
        assert_eq!(items[3]["provider"], "Google AI Ultra");
        assert_eq!(items[4]["provider"], "Some New Provider");
        assert!(items.iter().all(|i| i.get("account").is_none()));
    }

    #[test]
    fn multiple_accounts_split_into_cards_with_redacted_account() {
        let value = json!({ "reports": [
            { "provider": "anthropic", "metadata": { "email": "jonas@x", "subscriptionPlan": "max" }, "limits": [limit("Claude 7 Day", 0.1, "ok", json!(null))] },
            { "provider": "ollama", "metadata": {}, "limits": [] },
            { "provider": "openai-codex", "metadata": {}, "limits": [limit("7 days", 0.1, "ok", json!(null))] },
            { "provider": "anthropic", "metadata": { "email": "bob@y", "planType": "pro" }, "limits": [limit("Claude 7 Day", 0.2, "ok", json!(null))] },
            { "provider": "anthropic", "metadata": {}, "limits": [limit("Claude 7 Day", 0.3, "ok", json!(null))] },
        ] });
        let items = Usage::all_meters(&value)["items"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(items.len(), 4);
        assert_eq!(items[0]["card"], "anthropic#0");
        assert_eq!(items[0]["account"], "jo… · max");
        assert_eq!(items[1]["card"], "openai-codex#0");
        assert!(items[1].get("account").is_none());
        assert_eq!(items[2]["card"], "anthropic#1");
        assert_eq!(items[2]["account"], "bo… · pro");
        assert_eq!(items[3]["card"], "anthropic#2");
        assert!(items[3].get("account").is_none());
    }

    #[test]
    fn status_follows_limit_status_pct_and_limit_reached() {
        let value = json!({ "reports": [
            { "provider": "a", "metadata": {}, "limits": [
                limit("ok", 0.79, "ok", json!(null)),
                limit("warn pct", 0.8, "ok", json!(null)),
                limit("warn status", 0.1, "warning", json!(null)),
                limit("error pct", 1.5, "ok", json!(null)),
                limit("error status", 0.1, "exhausted", json!(null)),
            ] },
            { "provider": "b", "metadata": { "limitReached": true }, "limits": [limit("reached", 0.1, "ok", json!(null))] },
        ] });
        let items = Usage::all_meters(&value)["items"]
            .as_array()
            .unwrap()
            .clone();
        let statuses: Vec<&str> = items
            .iter()
            .map(|i| i["status"].as_str().unwrap())
            .collect();
        assert_eq!(
            statuses,
            ["ok", "warning", "warning", "error", "error", "error"]
        );
        assert_eq!(items[3]["pct"], 100.0);
    }

    #[test]
    fn data_list_offers_all_and_claude() {
        let usage = Usage::new(Manifest::parse(MANIFEST).unwrap(), &Value::Null);
        let list = usage
            .call(method::DATA_LIST, json!({}), Duration::ZERO)
            .unwrap();
        let ids: Vec<&str> = list["sources"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["all", "claude"]);
    }
}
