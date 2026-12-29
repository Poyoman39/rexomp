use std::path::PathBuf;
use std::sync::{Condvar, Mutex};

use rexomp_exec::{ExecError, Output};

use super::*;

#[test]
fn omp_usage_becomes_eclips_meters() {
    let value = json!({ "reports": [{
        "metadata": { "email": "ann@x", "subscriptionPlan": "max" },
        "resetCredits": { "availableCount": 2 },
        "limits": [
            { "label": "Claude 5 Hour", "amount": { "usedFraction": 0.25 }, "window": { "resetsAt": 1_700_000_000 } },
            { "label": "Claude 7 Day (Opus)", "amount": { "usedFraction": 0.5 }, "window": {} },
        ] }] });
    let data = Usage::meters(&value);
    assert_eq!(data["meta"]["account"], "an… · max · 2 resets available");
    assert_eq!(
        data["items"][0],
        json!({ "label": "Session 5h", "pct": 25.0, "resets_at": 1_700_000_000_000_u64 })
    );
    assert_eq!(data["items"][1]["label"], "Week Opus");
}

fn usage(agents: &[&'static str]) -> Usage {
    let ctx = Context {
        project: "demo".to_owned(),
        root: PathBuf::from("/demo"),
        state: PathBuf::from("/state"),
        config: PathBuf::from("/config"),
        worktrees: None,
        agents: agents.to_vec(),
    };
    Usage::new(Manifest::parse(MANIFEST).unwrap(), &ctx, &Value::Null)
}

fn omp_meters(value: &Value) -> Value {
    Usage::draw(&Usage::cards(&[], value))
}

fn limit(label: &str, used: f64, status: &str, resets_at: Value) -> Value {
    json!({ "label": label, "status": status, "amount": { "usedFraction": used }, "window": { "resetsAt": resets_at } })
}

#[test]
fn single_account_providers_become_cards_without_account() {
    let value = json!({ "reports": [
        { "provider": "anthropic", "metadata": { "email": "ann@x", "subscriptionPlan": "max" },
          "limits": [limit("Claude 7 Day", 0.06, "ok", json!(1_798_110_000_000_u64)), limit("Claude 7 Day (Fable)", 0.04, "ok", json!(null))] },
        { "provider": "openai-codex", "metadata": { "email": "ann@x", "planType": "pro" },
          "limits": [limit("7 days", 0.05, "ok", json!(1_798_412_457_u64))] },
        { "provider": "google-ai-ultra", "metadata": {}, "limits": [limit("Monthly allowance", 0.008, "ok", json!(null))] },
        { "provider": "some_new-provider", "metadata": {}, "limits": [limit("Daily", 0.5, "ok", json!(null))] },
    ] });
    let items = omp_meters(&value)["items"].as_array().unwrap().clone();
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
        { "provider": "anthropic", "metadata": { "email": "ann@x", "subscriptionPlan": "max" }, "limits": [limit("Claude 7 Day", 0.1, "ok", json!(null))] },
        { "provider": "ollama", "metadata": {}, "limits": [] },
        { "provider": "openai-codex", "metadata": {}, "limits": [limit("7 days", 0.1, "ok", json!(null))] },
        { "provider": "anthropic", "metadata": { "email": "bob@y", "planType": "pro" }, "limits": [limit("Claude 7 Day", 0.2, "ok", json!(null))] },
        { "provider": "anthropic", "metadata": {}, "limits": [limit("Claude 7 Day", 0.3, "ok", json!(null))] },
    ] });
    let items = omp_meters(&value)["items"].as_array().unwrap().clone();
    assert_eq!(items.len(), 4);
    assert_eq!(items[0]["card"], "anthropic#0");
    assert_eq!(items[0]["account"], "an… · max");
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
    let items = omp_meters(&value)["items"].as_array().unwrap().clone();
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
    let usage = usage(&[]);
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

#[derive(Clone)]
enum Reply {
    Text(String),
    Missing,
    Hangs,
}

/// Replies by command line prefix; each call waits until `together` of them run at once.
struct Machine {
    replies: Vec<(&'static str, Reply)>,
    together: usize,
    running: Mutex<Vec<String>>,
    started: Condvar,
}

impl Runner for Machine {
    fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
        let line = cmd.to_string();
        let mut running = self.running.lock().unwrap();
        running.push(line.clone());
        self.started.notify_all();
        let (running, late) = self
            .started
            .wait_timeout_while(running, Duration::from_secs(5), |running| {
                running.len() < self.together
            })
            .unwrap();
        assert!(!late.timed_out(), "not in parallel: {running:?}");
        let reply = self
            .replies
            .iter()
            .find(|(start, _)| line.starts_with(start));
        match reply.map_or(Reply::Missing, |(_, reply)| reply.clone()) {
            Reply::Text(stdout) => Ok(Output {
                code: 0,
                stdout,
                stderr: String::new(),
            }),
            Reply::Missing => Err(ExecError::Spawn {
                cmd: line,
                source: std::io::ErrorKind::NotFound.into(),
            }),
            Reply::Hangs => Err(ExecError::Timeout {
                cmd: line,
                after: cmd.deadline(),
            }),
        }
    }
}

const LOGIN: &str = r#"{"loggedIn":true,"authMethod":"claude.ai","email":"Ann@example.com","subscriptionType":"max","planTier":"max_20x"}"#;
const API_KEY: &str =
    r#"{"loggedIn":true,"authMethod":"api_key","apiKeySource":"ANTHROPIC_API_KEY"}"#;

fn claude_usage(rate_limits: Value) -> String {
    let init = json!({ "type": "system", "subtype": "init", "session_id": "s" });
    let answer = json!({
        "type": "assistant",
        "message": { "content": [{ "type": "text", "text": "Current week: 99% used" }] },
        "usage_report": { "session": {}, "rate_limits": rate_limits },
    });
    format!("{init}\n{answer}\n{}\n", json!({ "type": "result" }))
}

fn claude_limits() -> Value {
    json!({ "limits": [
        { "kind": "session", "group": "session", "percent": 12, "resets_at": null, "scope": null, "severity": "normal" },
        { "kind": "weekly_all", "group": "weekly", "percent": 31, "resets_at": "2026-12-31T11:00:00+00:00", "scope": null, "severity": "warning" },
        { "kind": "weekly_scoped", "group": "weekly", "percent": 5, "resets_at": null,
          "scope": { "model": { "display_name": "Fable" }, "surface": null }, "severity": "critical" },
        { "kind": "weekly_all", "group": "weekly", "percent": null, "resets_at": null },
    ], "extra_usage": null })
}

fn codex_answers(limits: Value, account: Value) -> String {
    [
        json!({ "id": 1, "result": { "userAgent": "rexomp/0.180.0" } }),
        json!({ "id": 2, "method": "item/tool/call", "params": {} }),
        json!({ "id": 2, "result": limits }),
        json!({ "method": "account/updated", "params": {} }),
        json!({ "id": 3, "result": { "account": account } }),
    ]
    .iter()
    .map(|line| format!("{line}\n"))
    .collect()
}

fn codex_window(used: u64, mins: u64) -> Value {
    json!({ "usedPercent": used, "windowDurationMins": mins, "resetsAt": 1_799_135_698_u64 })
}

fn codex_usage() -> String {
    codex_answers(
        json!({ "rateLimits": {}, "rateLimitsByLimitId": {
            "codex": { "limitName": null, "primary": codex_window(40, 300), "secondary": codex_window(2, 10_080), "rateLimitReachedType": null },
            "codex_bengalfox": { "limitName": "GPT-5.3-Codex-Spark", "primary": codex_window(7, 10_080), "secondary": null, "rateLimitReachedType": "rate_limit_reached" },
        } }),
        json!({ "type": "chatgpt", "email": "ann@example.com", "planType": "pro" }),
    )
}

fn agy_usage() -> String {
    let bucket = |id: &str, window: &str, left: Value, reset: Value| json!({ "id": id, "name": "n", "window": window, "remaining_fraction": left, "reset_time": reset });
    json!({ "status": "SUCCESS", "command": { "name": "usage", "data": { "groups": [
        { "name": "Gemini Models", "buckets": [
            bucket("gemini-weekly", "weekly", json!(0.75), json!("2026-12-29T21:37:17Z")),
            bucket("gemini-5h", "5h", json!(0), json!(null)),
        ] },
        { "name": "Claude and GPT models", "buckets": [
            bucket("3p-weekly", "weekly", json!(1), json!(null)),
            bucket("3p-5h", "5h", json!(0.5), json!(null)),
        ] },
    ] } } })
    .to_string()
}

fn omp_usage() -> String {
    let report = |provider: &str, email: &str| json!({ "provider": provider, "metadata": { "email": email }, "limits": [limit("omp's", 0.5, "ok", json!(null))] });
    json!({ "reports": [
        report("github-copilot", "ann@example.com"),
        report("google-ai-ultra", "ann@example.com"),
        report("openai-codex", "ann@example.com"),
        report("anthropic", "ANN@example.com"),
    ] })
    .to_string()
}

fn fetch(
    agents: &[&'static str],
    together: usize,
    replies: Vec<(&'static str, Reply)>,
) -> (Result<Value, String>, Vec<String>) {
    let machine = Machine {
        replies,
        together,
        running: Mutex::default(),
        started: Condvar::new(),
    };
    let answer = usage(agents).all(&machine);
    (answer, machine.running.into_inner().unwrap())
}

/// `card: label pct%`, or `card: status` without a label.
fn lines(answer: Result<Value, String>) -> Vec<String> {
    answer.unwrap()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let card = item["card"].as_str().unwrap();
            match item["label"].as_str() {
                Some(label) => format!("{card}: {label} {:.0}%", item["pct"].as_f64().unwrap()),
                None => format!("{card}: {}", item["status"].as_str().unwrap()),
            }
        })
        .collect()
}

fn text(text: impl Into<String>) -> Reply {
    Reply::Text(text.into())
}

const EVERY: [&str; 4] = ["agy", "claude", "codex", "omp"];

#[test]
fn an_omp_only_config_asks_nothing_else() {
    let (answer, asked) = fetch(&["omp"], 1, vec![("omp", text(omp_usage()))]);
    assert_eq!(asked, ["omp usage --json"]);
    assert_eq!(
        answer.unwrap(),
        omp_meters(&serde_json::from_str(&omp_usage()).unwrap())
    );
    assert!(fetch(&["omp"], 1, vec![]).0.is_err());
}

#[test]
fn direct_answers_come_first_and_replace_omp_s_of_the_same_account() {
    let (answer, _) = fetch(
        &EVERY,
        5,
        vec![
            ("omp", text(omp_usage())),
            ("claude auth", text(LOGIN)),
            ("claude -p", text(claude_usage(claude_limits()))),
            ("codex", text(codex_usage())),
            ("agy", text(agy_usage())),
        ],
    );
    let items = answer.clone().unwrap()["items"].take();
    assert_eq!(
        lines(answer),
        [
            "anthropic#0: Claude 5 Hour 12%",
            "anthropic#0: Claude 7 Day 31%",
            "anthropic#0: Claude 7 Day (Fable) 5%",
            "openai-codex#0: 5 hours 40%",
            "openai-codex#0: 7 days 2%",
            "openai-codex#0: 7 days (Spark) 7%",
            "antigravity#0: Week 25%",
            "antigravity#0: 5h 100%",
            "github-copilot#0: omp's 50%",
            "google-ai-ultra#0: omp's 50%",
        ]
    );
    let field = |key: &str| -> Vec<Value> {
        items.as_array().unwrap()[..8]
            .iter()
            .map(|item| item[key].clone())
            .collect()
    };
    assert_eq!(
        json!(field("status")),
        json!(["ok", "warning", "error", "ok", "ok", "error", "ok", "error"])
    );
    let codex_reset = 1_799_135_698_000_u64;
    assert_eq!(
        json!(field("resets_at")),
        json!([
            null,
            1_798_714_800_000_u64,
            null,
            codex_reset,
            codex_reset,
            codex_reset,
            1_798_580_237_000_u64,
            null
        ])
    );
    assert_eq!(items[6]["provider"], "Antigravity");
    assert!(
        items
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i.get("account").is_none())
    );
}

#[test]
fn another_account_of_omp_keeps_its_card() {
    let report = |email: Value| json!({ "provider": "anthropic", "metadata": { "email": email, "subscriptionPlan": "Pro" }, "limits": [limit("omp's", 0.5, "ok", json!(null))] });
    let accounts = |login: &str, reports: Vec<Value>| -> Vec<Value> {
        let answer = direct::claude(&claude_usage(claude_limits()), login);
        let direct = [(Cli::Claude, answer)];
        let mut drawn = Usage::draw(&Usage::cards(&direct, &json!({ "reports": reports })));
        let mut items: Vec<Value> = serde_json::from_value(drawn["items"].take()).unwrap();
        items.dedup_by_key(|item| item["card"].clone());
        items.iter().map(|item| item["account"].clone()).collect()
    };
    let (ann, bob) = (json!("ann@example.com"), json!("bob@example.com"));
    assert_eq!(accounts(LOGIN, vec![report(ann.clone())]), [Value::Null]);
    assert_eq!(
        accounts(LOGIN, vec![report(bob.clone()), report(ann.clone())]),
        ["An… · Max 20x", "bo… · Pro"]
    );
    // An account that cannot be told is omp's only when omp has a single one.
    assert_eq!(accounts("", vec![report(bob.clone())]), [Value::Null]);
    assert_eq!(accounts(LOGIN, vec![report(json!(null))]), [Value::Null]);
    assert_eq!(
        json!(accounts("", vec![report(ann), report(bob)])),
        json!([null, "an… · Pro", "bo… · Pro"])
    );
}

#[test]
fn a_cli_that_hangs_leaves_omp_s_card_else_says_unavailable() {
    let replies = || {
        vec![
            ("claude auth", text(LOGIN)),
            ("claude -p", Reply::Hangs),
            ("codex", text(codex_usage())),
            ("agy", text("not json")),
        ]
    };
    let codex = [
        "openai-codex#0: 5 hours 40%",
        "openai-codex#0: 7 days 2%",
        "openai-codex#0: 7 days (Spark) 7%",
    ];
    for omp in [Reply::Missing, Reply::Hangs, text("not json")] {
        let mut replies = replies();
        replies.push(("omp", omp));
        let shown = lines(fetch(&EVERY, 5, replies).0);
        assert_eq!(shown[0], "anthropic#0: unavailable");
        assert_eq!(shown[1..4], codex);
        assert_eq!(shown[4..], ["antigravity#0: unavailable"]);
    }
    let mut replies = replies();
    replies.push(("omp", text(omp_usage())));
    let shown = lines(fetch(&EVERY, 5, replies).0);
    assert_eq!(shown[0], "anthropic#0: omp's 50%");
    assert_eq!(shown[1..4], codex);
}

#[test]
fn a_cli_that_is_not_installed_or_has_an_api_key_has_no_card() {
    let (answer, _) = fetch(&EVERY, 5, vec![("omp", text(r#"{"reports":[]}"#))]);
    assert!(lines(answer).is_empty());
    let (answer, _) = fetch(
        &["claude", "codex"],
        4,
        vec![
            ("omp", text(omp_usage())),
            ("claude auth", text(API_KEY)),
            ("claude -p", text(r#"{"type":"assistant","message":{}}"#)),
            (
                "codex",
                text(codex_answers(json!(null), json!({ "type": "apiKey" }))),
            ),
        ],
    );
    assert_eq!(
        lines(answer),
        [
            "anthropic#0: omp's 50%",
            "openai-codex#0: omp's 50%",
            "github-copilot#0: omp's 50%",
            "google-ai-ultra#0: omp's 50%",
        ]
    );
}

#[test]
fn an_answer_without_limits_is_unavailable() {
    let empty = [
        json!(null),
        json!({ "limits": null }),
        json!({ "limits": [] }),
    ];
    for rate_limits in empty {
        assert_eq!(
            direct::claude(&claude_usage(rate_limits), LOGIN),
            Answer::Unavailable
        );
    }
    let setup_token = r#"{"loggedIn":true,"authMethod":"oauth_token"}"#;
    let logged_out = r#"{"loggedIn":false,"authMethod":"none"}"#;
    for login in [setup_token, logged_out, ""] {
        assert_eq!(direct::claude("", login), Answer::Unavailable);
    }
    for limits in [
        json!(null),
        json!({ "rateLimits": { "primary": null }, "rateLimitsByLimitId": null }),
    ] {
        assert_eq!(
            direct::codex(&codex_answers(limits, json!(null))),
            Answer::Unavailable
        );
    }
    let unknown = r#"{"id":"gemini-5h","window":"5h","remaining_fraction":null}"#;
    let left_out = r#"{"id":"3p-5h","window":"5h","remaining_fraction":0.5}"#;
    for buckets in ["null".to_owned(), format!("[{unknown},{left_out}]")] {
        let answer = format!(r#"{{"command":{{"data":{{"groups":[{{"buckets":{buckets}}}]}}}}}}"#);
        assert_eq!(direct::agy(&answer), Answer::Unavailable);
    }
}

#[test]
fn codex_without_limits_by_id_gives_its_only_ones() {
    let limits = json!({ "rateLimits": { "primary": codex_window(3, 1440), "secondary": { "usedPercent": 4 }, "planType": "plus" } });
    let Answer::Report(report) = direct::codex(&codex_answers(limits, json!(null))) else {
        panic!("no report");
    };
    assert_eq!(report["metadata"]["planType"], "plus");
    assert_eq!(report["limits"][0]["label"], "1 day");
    assert_eq!(report["limits"][1]["label"], "Secondary window");
}
