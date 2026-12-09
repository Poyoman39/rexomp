//! Built-in `usage`: `omp usage --json -p anthropic` as eclips' claude meters (Spec §7.3).

use std::time::Duration;

use rexomp_exec::{Cmd, Runner, System};
use serde_json::{Value, json};

use crate::api::{Plugin, PluginError, method};
use crate::manifest::Manifest;

pub const MANIFEST: &str = r#"
name = "usage"
version = "1"
api = 1
description = "Claude usage meters from omp usage"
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

    fn claude(&self, runner: &dyn Runner) -> Result<Value, String> {
        let out = runner
            .run(&Cmd::new("omp", self.deadline).args(["usage", "--json", "-p", "anthropic"]))
            .map_err(|e| e.to_string())?;
        if !out.success() {
            return Err(format!("omp usage: {}", out.stderr.trim()));
        }
        let value: Value =
            serde_json::from_str(&out.stdout).map_err(|e| format!("omp usage: {e}"))?;
        Ok(Self::meters(&value))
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
                // Seconds or milliseconds, depending on the omp version.
                let resets_at = limit["window"]["resetsAt"].as_f64().map(|t| {
                    if t < 1e12 {
                        (t * 1000.0) as u64
                    } else {
                        t as u64
                    }
                });
                let pct = limit["amount"]["usedFraction"]
                    .as_f64()
                    .map_or(0.0, |f| f * 100.0);
                json!({ "label": label, "pct": pct, "resets_at": resets_at })
            })
            .collect();
        json!({ "shape": "records", "items": items, "meta": { "account": account } })
    }
}

impl Plugin for Usage {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn call(&self, method: &str, params: Value, _: Duration) -> Result<Value, PluginError> {
        match (method, params["source"].as_str()) {
            (method::DATA_LIST, _) => Ok(
                json!({ "sources": [{ "id": "claude", "shape": "meters", "refresh_every": "10m" }] }),
            ),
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
}
