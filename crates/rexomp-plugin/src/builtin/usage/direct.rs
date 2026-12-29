//! Claude Code, Codex and Antigravity asked for their own limits, without a model turn. Their
//! answers become reports in omp's form, so every card is drawn the same way.

use std::thread;
use std::time::Duration;

use jiff::Timestamp;
use rexomp_exec::{Cmd, ExecError, Output, Runner};
use serde_json::{Value, json};

const CLAUDE_USAGE: &str = concat!(
    r#"{"type":"user","message":{"role":"user","content":"/usage"},"#,
    r#""parent_tool_use_id":null,"session_id":""}"#,
    "\n"
);

const RATE_LIMITS_ID: u64 = 2;
const ACCOUNT_ID: u64 = 3;
const CODEX_REQUESTS: &str = concat!(
    r#"{"id":1,"method":"initialize","params":{"clientInfo":{"name":"rexomp","title":"rexomp","version":""#,
    env!("CARGO_PKG_VERSION"),
    "\"}}}\n",
    r#"{"method":"initialized"}"#,
    "\n",
    r#"{"id":2,"method":"account/rateLimits/read","params":null}"#,
    "\n",
    r#"{"id":3,"method":"account/read","params":{}}"#,
    "\n"
);

/// In the order of their cards.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Cli {
    Claude,
    Codex,
    Agy,
}

#[derive(PartialEq, Debug)]
pub(super) enum Answer {
    Report(Value),
    /// Not installed, or a login without a quota, such as an API key.
    NoQuota,
    Unavailable,
}

impl Cli {
    pub(super) const ALL: [Cli; 3] = [Cli::Claude, Cli::Codex, Cli::Agy];

    pub(super) fn agent(self) -> &'static str {
        match self {
            Cli::Claude => "claude",
            Cli::Codex => "codex",
            Cli::Agy => "agy",
        }
    }

    /// omp's id for the same limits. omp has none for agy's: its Google reports count others.
    pub(super) fn provider(self) -> &'static str {
        match self {
            Cli::Claude => "anthropic",
            Cli::Codex => "openai-codex",
            Cli::Agy => "antigravity",
        }
    }

    pub(super) fn ask(self, runner: &dyn Runner, deadline: Duration) -> Answer {
        let cmd = Cmd::new(self.agent(), deadline);
        let (answered, login) = match self {
            Cli::Claude => {
                let login = Cmd::new(self.agent(), deadline).args(["auth", "status", "--json"]);
                let usage = cmd
                    .args(["-p", "--input-format", "stream-json"])
                    .args(["--output-format", "stream-json", "--verbose"])
                    .args(["--no-session-persistence", "--safe-mode"])
                    .stdin(CLAUDE_USAGE);
                thread::scope(|scope| {
                    let login = scope.spawn(|| runner.run(&login));
                    (runner.run(&usage), login.join().ok())
                })
            }
            Cli::Codex => (
                runner.run(
                    &cmd.arg("app-server")
                        .stdin(CODEX_REQUESTS)
                        .until(2, |line| codex_answer(line).is_some()),
                ),
                None,
            ),
            Cli::Agy => (runner.run(&cmd.args(["usage", "--json"])), None),
        };
        let stdout = match answered {
            Ok(Output { stdout, .. }) => stdout,
            Err(ExecError::Spawn { .. }) => return Answer::NoQuota,
            Err(ExecError::Timeout { .. }) => String::new(),
        };
        match self {
            Cli::Claude => {
                let login = login.and_then(Result::ok).map(|out| out.stdout);
                claude(&stdout, &login.unwrap_or_default())
            }
            Cli::Codex => codex(&stdout),
            Cli::Agy => agy(&stdout),
        }
    }

    fn report(self, metadata: Value, limits: Vec<Value>) -> Answer {
        if limits.is_empty() {
            return Answer::Unavailable;
        }
        Answer::Report(json!({
            "provider": self.provider(),
            "metadata": metadata,
            "limits": limits,
        }))
    }
}

fn limit(label: String, used_fraction: f64, status: &str, resets_at: Value) -> Value {
    json!({
        "label": label,
        "status": status,
        "amount": { "usedFraction": used_fraction },
        "window": { "resetsAt": resets_at },
    })
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn iso_ms(value: &Value) -> Value {
    value
        .as_str()
        .and_then(|text| text.parse::<Timestamp>().ok())
        .map_or(Value::Null, |at| json!(at.as_millisecond()))
}

/// `SDKUsageReport`: <https://code.claude.com/docs/en/agent-sdk/typescript>, experimental.
pub(super) fn claude(usage: &str, login: &str) -> Answer {
    let report = usage
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|line| line["type"] == "assistant" && line["usage_report"].is_object())
        .unwrap_or_default();
    let limits: Vec<Value> = items(&report["usage_report"]["rate_limits"]["limits"])
        .filter_map(claude_limit)
        .collect();
    let login: Value = serde_json::from_str(login).unwrap_or_default();
    let has_quota = matches!(
        login["authMethod"].as_str(),
        None | Some("claude.ai" | "oauth_token")
    );
    if limits.is_empty() && login["loggedIn"] == true && !has_quota {
        return Answer::NoQuota;
    }
    let plan = [&login["planTier"], &login["subscriptionType"]]
        .into_iter()
        .find_map(Value::as_str)
        .map(super::capitalized);
    Cli::Claude.report(json!({ "email": login["email"], "planType": plan }), limits)
}

fn claude_limit(row: &Value) -> Option<Value> {
    let scope = &row["scope"];
    let scope = [&scope["model"], &scope["surface"]]
        .into_iter()
        .find_map(|scope| scope["display_name"].as_str());
    let window = match (row["kind"].as_str()?, scope) {
        ("session", _) => "5 Hour".to_owned(),
        ("weekly_all", _) | ("weekly_scoped", Some(_)) => "7 Day".to_owned(),
        (other, _) => super::capitalized(other),
    };
    let label = match scope {
        Some(scope) => format!("Claude {window} ({scope})"),
        None => format!("Claude {window}"),
    };
    let status = match row["severity"].as_str() {
        Some("critical") => "error",
        Some("warning") => "warning",
        _ => "ok",
    };
    let used = row["percent"].as_f64()? / 100.0;
    Some(limit(label, used, status, iso_ms(&row["resets_at"])))
}

/// An answer to one of our two questions: a `method` marks the server's own messages.
fn codex_answer(line: &str) -> Option<(u64, Value)> {
    let mut message: Value = serde_json::from_str(line).ok()?;
    let id = message["id"].as_u64()?;
    (matches!(id, RATE_LIMITS_ID | ACCOUNT_ID) && message.get("method").is_none())
        .then(|| (id, message["result"].take()))
}

pub(super) fn codex(stdout: &str) -> Answer {
    let (mut limits, mut account) = (Value::Null, Value::Null);
    for (id, mut result) in stdout.lines().filter_map(codex_answer) {
        match id {
            ACCOUNT_ID => account = result["account"].take(),
            _ => limits = result,
        }
    }
    if account["type"]
        .as_str()
        .is_some_and(|kind| kind != "chatgpt")
    {
        return Answer::NoQuota;
    }
    let snapshots: Vec<(&str, &Value)> = match limits["rateLimitsByLimitId"].as_object() {
        Some(by_id) if !by_id.is_empty() => {
            by_id.iter().map(|(id, one)| (id.as_str(), one)).collect()
        }
        _ => vec![("codex", &limits["rateLimits"])],
    };
    let plan = [&account["planType"], &snapshots[0].1["planType"]]
        .into_iter()
        .find_map(Value::as_str);
    let rows = snapshots
        .iter()
        .flat_map(|(id, snapshot)| {
            ["primary", "secondary"]
                .into_iter()
                .filter_map(|key| codex_limit(id, snapshot, key))
        })
        .collect();
    Cli::Codex.report(json!({ "email": account["email"], "planType": plan }), rows)
}

fn codex_limit(id: &str, snapshot: &Value, key: &str) -> Option<Value> {
    let window = &snapshot[key];
    let used = window["usedPercent"].as_f64()? / 100.0;
    let plural = |count: u64, unit: &str| match count {
        1 => format!("1 {unit}"),
        _ => format!("{count} {unit}s"),
    };
    let length = match window["windowDurationMins"].as_u64() {
        Some(mins @ 1440..) => plural((mins + 720) / 1440, "day"),
        Some(mins) => plural(((mins + 30) / 60).max(1), "hour"),
        None => format!("{} window", super::capitalized(key)),
    };
    // omp's names: none for the main limit, `Spark` for that model's.
    let name = snapshot["limitName"].as_str().unwrap_or(id);
    let label = if id == "codex" {
        length
    } else if name.to_lowercase().contains("spark") {
        format!("{length} (Spark)")
    } else {
        format!("{length} ({name})")
    };
    let status = if snapshot["rateLimitReachedType"].is_null() {
        "ok"
    } else {
        "limit_reached"
    };
    Some(limit(label, used, status, window["resetsAt"].clone()))
}

/// Only the Gemini limits: those of the Claude and GPT models are left out on purpose.
pub(super) fn agy(stdout: &str) -> Answer {
    let answer: Value = serde_json::from_str(stdout).unwrap_or_default();
    let limits = items(&answer["command"]["data"]["groups"])
        .flat_map(|group| items(&group["buckets"]))
        .filter(|bucket| {
            bucket["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("gemini-"))
        })
        .filter_map(|bucket| {
            let label = match bucket["window"].as_str()? {
                "weekly" => "Week",
                other => other,
            };
            let used = 1.0 - bucket["remaining_fraction"].as_f64()?;
            Some(limit(
                label.to_owned(),
                used,
                "ok",
                iso_ms(&bucket["reset_time"]),
            ))
        })
        .collect();
    Cli::Agy.report(Value::Null, limits)
}
