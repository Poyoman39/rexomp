use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use jiff::Timestamp;
use rexomp_exec::{Cmd, Runner, System};
use serde_json::{Value, json};

use crate::api::{Context, Plugin, PluginError, method};
use crate::manifest::Manifest;

pub const MANIFEST: &str = r#"
name = "issues"
version = "1"
api = 1
description = "Your issues: Notion tickets, the repo's GitHub issues and the PRs awaiting your review"
contributes = ["data"]
[[settings]]
key = "github"
kind = "bool"
since = "1.0.0"
description = "Shows the repo's open GitHub issues assigned to you in the issues panel; defaults to false."
"#;

const NOTION_QUERY: &str = r#"curl -sS --max-time 15 -H @<(printf 'Authorization: Bearer %s\n' "$NOTION_TOKEN") -H 'Notion-Version: 2022-06-28' -H 'Content-Type: application/json' -X POST -d "$1" "https://api.notion.com/v1/databases/$0/query""#;

const NOTION_DEADLINE: Duration = Duration::from_secs(20);
const GH_DEADLINE: Duration = Duration::from_secs(15);

struct NotionSource {
    database: Option<String>,
    filter: Value,
    fields: Vec<String>,
    hide: Vec<String>,
}

pub struct Issues {
    manifest: Manifest,
    root: PathBuf,
    github: bool,
    notion_token: Option<String>,
    notion: BTreeMap<String, NotionSource>,
    repo: OnceLock<String>,
}

impl Issues {
    pub fn new(manifest: Manifest, ctx: &Context, config: &Value) -> Issues {
        let notion = config["notion"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(id, _)| is_source_id(id))
            .map(|(id, table)| {
                (
                    id.clone(),
                    NotionSource {
                        database: table["database"].as_str().map(str::to_owned),
                        filter: table["filter"].clone(),
                        fields: table["fields"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|name| name.as_str().map(str::to_owned))
                            .collect(),
                        hide: table["hide"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|value| value.as_str().map(str::to_owned))
                            .collect(),
                    },
                )
            })
            .collect();
        Issues {
            manifest,
            root: ctx.root.clone(),
            github: config["github"].as_bool().unwrap_or(false),
            notion_token: config["notion_token"].as_str().map(str::to_owned),
            notion,
            repo: OnceLock::new(),
        }
    }

    fn get_sources(&self) -> Value {
        let notion = self.notion.keys().map(
            |id| json!({ "id": format!("notion.{id}"), "shape": "records", "refresh_every": "5m" }),
        );
        let github = ["github", "reviews"]
            .into_iter()
            .map(|id| json!({ "id": id, "shape": "records", "refresh_every": "2m" }));
        json!({ "sources": notion.chain(github).collect::<Vec<_>>() })
    }

    fn get_token(&self) -> Option<String> {
        ["NOTION_TOKEN", "REXOMP_NOTION_TOKEN"]
            .into_iter()
            .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
            .or_else(|| self.notion_token.clone())
    }

    fn fetch(&self, runner: &dyn Runner, source: &str, now: Timestamp) -> Result<Value, String> {
        match source {
            "github" => self.fetch_github(runner, now),
            "reviews" => self.fetch_reviews(runner, now),
            other => match other.strip_prefix("notion.") {
                Some(id) => self.fetch_notion(runner, id, self.get_token().as_deref(), now),
                None => Err(format!("no source {other}")),
            },
        }
    }

    fn fetch_notion(
        &self,
        runner: &dyn Runner,
        id: &str,
        token: Option<&str>,
        now: Timestamp,
    ) -> Result<Value, String> {
        let Some(source) = self.notion.get(id) else {
            return Ok(to_off());
        };
        let database = source.database.as_deref().ok_or(format!(
            "notion: plugins.issues.notion.{id} has no database"
        ))?;
        let token =
            token.ok_or("notion: no token (NOTION_TOKEN or plugins.issues.notion_token)")?;
        let body = json!({ "filter": source.filter }).to_string();
        let cmd = Cmd::new("bash", NOTION_DEADLINE)
            .args(["-c", NOTION_QUERY, database, &body])
            .env("NOTION_TOKEN", token);
        let out = runner.run(&cmd).map_err(|e| format!("notion: {e}"))?;
        if !out.success() {
            return Err(format!("notion: {}", out.stderr.trim()));
        }
        let response: Value =
            serde_json::from_str(&out.stdout).map_err(|e| format!("notion: {e}"))?;
        if response["object"] == "error" {
            return Err(format!(
                "notion: {}",
                response["message"].as_str().unwrap_or("request failed")
            ));
        }
        let pages: &[Value] = response["results"].as_array().map_or(&[], Vec::as_slice);
        let items: Vec<Value> = pages
            .iter()
            .map(|page| to_notion_record(page, &source.fields, &source.hide, now))
            .collect();
        let unknown: Vec<&String> = source
            .fields
            .iter()
            .filter(|name| {
                !pages.is_empty()
                    && pages
                        .iter()
                        .all(|page| page["properties"].get(name.as_str()).is_none())
            })
            .collect();
        Ok(if unknown.is_empty() {
            json!({ "shape": "records", "items": items })
        } else {
            json!({ "shape": "records", "items": items, "meta": { "unknown_fields": unknown } })
        })
    }

    fn fetch_github(&self, runner: &dyn Runner, now: Timestamp) -> Result<Value, String> {
        if !self.github {
            return Ok(to_off());
        }
        let repo = self.get_repo(runner)?;
        let issues = self.run_gh(
            runner,
            &[
                "issue",
                "list",
                "--assignee",
                "@me",
                "--state",
                "open",
                "--json",
                "number,title,url,createdAt",
            ],
        )?;
        let items: Vec<Value> = issues
            .iter()
            .map(|issue| {
                let number = issue["number"].as_u64().unwrap_or_default();
                json!({
                    "id": number.to_string(),
                    "ref": format!("#{number}"),
                    "title": issue["title"],
                    "url": issue["url"],
                    "days": to_days(&issue["createdAt"], now),
                })
            })
            .map(to_compact)
            .collect();
        Ok(json!({ "shape": "records", "items": items, "meta": { "repo": repo } }))
    }

    fn fetch_reviews(&self, runner: &dyn Runner, now: Timestamp) -> Result<Value, String> {
        let Ok(repo) = self.get_repo(runner) else {
            return Ok(to_off());
        };
        let pulls = self.run_gh(
            runner,
            &[
                "pr",
                "list",
                "--search",
                "review-requested:@me",
                "--state",
                "open",
                "--json",
                "number,title,url,author,createdAt",
            ],
        )?;
        let items: Vec<Value> = pulls
            .iter()
            .map(|pull| {
                json!({
                    "pr": pull["number"],
                    "title": pull["title"],
                    "url": pull["url"],
                    "author": pull["author"]["login"],
                    "days": to_days(&pull["createdAt"], now),
                })
            })
            .map(to_compact)
            .collect();
        Ok(json!({ "shape": "records", "items": items, "meta": { "repo": repo } }))
    }

    fn run_gh(&self, runner: &dyn Runner, args: &[&str]) -> Result<Vec<Value>, String> {
        serde_json::from_str(&self.gh_stdout(runner, args)?).map_err(|e| format!("gh: {e}"))
    }

    fn gh_stdout(&self, runner: &dyn Runner, args: &[&str]) -> Result<String, String> {
        let out = runner
            .run(&Cmd::gh(GH_DEADLINE).args(args).cwd(&self.root))
            .map_err(|e| format!("gh: {e}"))?;
        if !out.success() {
            return Err(format!("gh: {}", out.stderr.trim()));
        }
        Ok(out.stdout)
    }

    /// `owner/name` from the origin remote, else from `gh` (a remote not on github.com); kept
    /// once found.
    fn get_repo(&self, runner: &dyn Runner) -> Result<String, String> {
        if let Some(repo) = self.repo.get() {
            return Ok(repo.clone());
        }
        let from_origin = runner
            .run(
                &Cmd::git(GH_DEADLINE)
                    .args(["remote", "get-url", "origin"])
                    .cwd(&self.root),
            )
            .ok()
            .filter(|out| out.success())
            .and_then(|out| parse_github_remote(&out.stdout));
        let repo = match from_origin {
            Some(repo) => repo,
            None => {
                let name = self.gh_stdout(
                    runner,
                    &[
                        "repo",
                        "view",
                        "--json",
                        "nameWithOwner",
                        "-q",
                        ".nameWithOwner",
                    ],
                )?;
                let name = name.trim();
                if name.is_empty() {
                    return Err("gh: no GitHub repo here".to_owned());
                }
                name.to_owned()
            }
        };
        Ok(self.repo.get_or_init(|| repo).clone())
    }
}

impl Plugin for Issues {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn call(&self, method: &str, params: Value, _: Duration) -> Result<Value, PluginError> {
        match (method, params["source"].as_str()) {
            (method::DATA_LIST, _) => Ok(self.get_sources()),
            (method::DATA_FETCH, Some(source)) => self
                .fetch(&System, source, Timestamp::now())
                .map_err(|e| PluginError::failed("issues", e)),
            (other, _) => Err(PluginError::unsupported("issues", other)),
        }
    }
}

fn is_source_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn to_off() -> Value {
    json!({ "shape": "records", "items": [], "meta": { "off": true } })
}

fn to_notion_record(page: &Value, fields: &[String], hide: &[String], now: Timestamp) -> Value {
    let properties: Vec<&Value> = page["properties"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, property)| property)
        .collect();
    let title: String = properties
        .iter()
        .find(|property| property["type"] == "title")
        .and_then(|property| property["title"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|part| part["plain_text"].as_str())
        .collect();
    let reference = properties
        .iter()
        .find(|property| property["type"] == "unique_id")
        .and_then(|property| {
            let number = property["unique_id"]["number"].as_u64()?;
            Some(match property["unique_id"]["prefix"].as_str() {
                Some(prefix) if !prefix.is_empty() => format!("{prefix}-{number}"),
                _ => number.to_string(),
            })
        });
    let record = to_compact(json!({
        "title": if title.trim().is_empty() { "Untitled" } else { title.trim() },
        "url": page["url"],
        "id": reference.as_deref().map(str::to_lowercase),
        "ref": reference,
        "days": to_days(&page["created_time"], now),
    }));
    let values: Vec<(String, Value)> = fields
        .iter()
        .map(|name| {
            (
                name.to_lowercase(),
                get_option_name(&page["properties"][name]),
            )
        })
        .collect();
    let hidden = values.iter().any(|(_, value)| {
        value
            .as_str()
            .is_some_and(|name| hide.iter().any(|h| h == name))
    });
    match record {
        Value::Object(base) => Value::Object(
            base.into_iter()
                .chain(values)
                .chain(hidden.then(|| ("hidden".to_owned(), json!(true))))
                .collect(),
        ),
        other => other,
    }
}

fn get_option_name(property: &Value) -> Value {
    ["select", "status"]
        .into_iter()
        .find(|kind| property["type"] == *kind)
        .and_then(|kind| property[kind]["name"].as_str())
        .filter(|name| !name.is_empty())
        .map_or(Value::Null, |name| json!(name))
}

fn to_days(created: &Value, now: Timestamp) -> Option<i64> {
    let created: Timestamp = created.as_str()?.parse().ok()?;
    Some((now.as_second() - created.as_second()).max(0) / 86_400)
}

fn to_compact(record: Value) -> Value {
    match record {
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .filter(|(_, value)| !value.is_null())
                .collect(),
        ),
        other => other,
    }
}

fn parse_github_remote(url: &str) -> Option<String> {
    let url = url.trim();
    let path = url
        .split_once("github.com:")
        .or_else(|| url.split_once("github.com/"))
        .map(|(_, path)| path)?;
    let name = path.trim_end_matches('/').trim_end_matches(".git");
    name.contains('/').then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use rexomp_exec::{ExecError, Output};

    use super::*;

    struct Scripted {
        answer: fn(&Cmd) -> String,
        seen: Mutex<Vec<Cmd>>,
    }

    impl Runner for Scripted {
        fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
            self.seen.lock().unwrap().push(cmd.clone());
            Ok(Output {
                code: 0,
                stdout: (self.answer)(cmd),
                stderr: String::new(),
            })
        }
    }

    fn scripted(answer: fn(&Cmd) -> String) -> Scripted {
        Scripted {
            answer,
            seen: Mutex::new(Vec::new()),
        }
    }

    fn build_issues(config: Value) -> Issues {
        let ctx = Context {
            project: "p".to_owned(),
            root: PathBuf::from("/repo"),
            state: PathBuf::from("/state"),
            config: PathBuf::from("/config"),
            worktrees: None,
            agents: Vec::new(),
        };
        Issues::new(Manifest::parse(MANIFEST).unwrap(), &ctx, &config)
    }

    fn to_args(cmd: &Cmd) -> Vec<String> {
        cmd.argv()
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    fn get_now() -> Timestamp {
        "2026-12-03T00:00:00Z".parse().unwrap()
    }

    #[test]
    fn a_notion_response_becomes_records_and_the_token_stays_out_of_argv() {
        let issues = build_issues(json!({ "notion": {
            "stories": { "database": "db1", "filter": { "property": "Status", "status": { "equals": "Open" } } },
            "Bad Id": { "database": "db2" },
        } }));
        let runner = scripted(|_| {
            json!({ "object": "list", "results": [
                { "url": "https://notion.so/a", "created_time": "2026-11-21T09:12:00.000Z", "properties": {
                    "Name": { "type": "title", "title": [{ "plain_text": "Fix " }, { "plain_text": "login" }] },
                    "ID": { "type": "unique_id", "unique_id": { "prefix": "ST", "number": 42 } },
                } },
                { "url": "https://notion.so/b", "properties": {
                    "Name": { "type": "title", "title": [] },
                } },
            ] })
            .to_string()
        });
        let value = issues
            .fetch_notion(&runner, "stories", Some("secret-token"), get_now())
            .unwrap();
        assert_eq!(
            value["items"],
            json!([
                { "title": "Fix login", "url": "https://notion.so/a", "id": "st-42", "ref": "ST-42", "days": 11 },
                { "title": "Untitled", "url": "https://notion.so/b" },
            ])
        );
        let seen = runner.seen.lock().unwrap();
        let args = to_args(&seen[0]);
        assert!(args.iter().all(|arg| !arg.contains("secret-token")));
        assert_eq!(args[2], "db1");
        assert!(args[3].contains("\"Status\""));
        let listed = issues.get_sources();
        let ids: Vec<&str> = listed["sources"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|source| source["id"].as_str())
            .collect();
        assert_eq!(ids, ["notion.stories", "github", "reviews"]);
    }

    #[test]
    fn a_notion_error_object_becomes_its_message() {
        let issues = build_issues(json!({ "notion": { "stories": { "database": "db1" } } }));
        let runner = scripted(|_| {
            json!({ "object": "error", "message": "API token is invalid." }).to_string()
        });
        assert_eq!(
            issues.fetch_notion(&runner, "stories", Some("t"), get_now()),
            Err("notion: API token is invalid.".to_owned())
        );
    }

    #[test]
    fn configured_fields_become_row_fields_and_unknown_ones_are_listed() {
        let issues = build_issues(json!({ "notion": {
            "stories": { "database": "db1", "fields": ["Lifecycle", "Status", "Nope"] },
        } }));
        let runner = scripted(|_| {
            json!({ "object": "list", "results": [
                { "url": "https://notion.so/a", "properties": {
                    "Lifecycle": { "type": "select", "select": { "name": "⏳ Fixed next deploy" } },
                    "Status": { "type": "status", "status": { "name": "In progress" } },
                } },
                { "url": "https://notion.so/b", "properties": {
                    "Lifecycle": { "type": "select", "select": null },
                } },
            ] })
            .to_string()
        });
        let value = issues
            .fetch_notion(&runner, "stories", Some("t"), get_now())
            .unwrap();
        assert_eq!(
            value["items"],
            json!([
                { "title": "Untitled", "url": "https://notion.so/a", "lifecycle": "⏳ Fixed next deploy", "status": "In progress", "nope": null },
                { "title": "Untitled", "url": "https://notion.so/b", "lifecycle": null, "status": null, "nope": null },
            ])
        );
        assert_eq!(value["meta"]["unknown_fields"], json!(["Nope"]));
    }

    #[test]
    fn rows_with_an_exact_hidden_value_are_marked_hidden() {
        let issues = build_issues(json!({ "notion": {
            "stories": { "database": "db1", "fields": ["Lifecycle"], "hide": ["🥊 Backlog"] },
        } }));
        let runner = scripted(|_| {
            json!({ "object": "list", "results": [
                { "url": "https://notion.so/a", "properties": {
                    "Lifecycle": { "type": "select", "select": { "name": "🥊 Backlog" } },
                } },
                { "url": "https://notion.so/b", "properties": {
                    "Lifecycle": { "type": "select", "select": { "name": "Backlog" } },
                } },
            ] })
            .to_string()
        });
        let value = issues
            .fetch_notion(&runner, "stories", Some("t"), get_now())
            .unwrap();
        assert_eq!(value["items"][0]["hidden"], json!(true));
        assert!(value["items"][1].get("hidden").is_none());
    }

    #[test]
    fn unconfigured_sources_are_off() {
        let issues = build_issues(Value::Null);
        let runner = scripted(|_| String::new());
        assert_eq!(
            issues
                .fetch_notion(&runner, "stories", Some("t"), get_now())
                .unwrap()["meta"]["off"],
            true
        );
        assert_eq!(
            issues.fetch_github(&runner, get_now()).unwrap()["meta"]["off"],
            true
        );
        assert!(runner.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn gh_issues_become_hash_refs_with_the_repo() {
        let issues = build_issues(json!({ "github": true }));
        let runner = scripted(|cmd| {
            match to_args(cmd)[0].as_str() {
            "remote" => "git@github.com:acme/app.git\n".to_owned(),
            _ => json!([{ "number": 7, "title": "Crash", "url": "https://github.com/acme/app/issues/7", "createdAt": "2026-11-01T00:00:00Z" }, { "number": 8, "title": "Old", "url": "https://github.com/acme/app/issues/8" }])
                .to_string(),
        }
        });
        let value = issues.fetch_github(&runner, get_now()).unwrap();
        assert_eq!(
            value["items"],
            json!([{ "id": "7", "ref": "#7", "title": "Crash", "url": "https://github.com/acme/app/issues/7", "days": 32 }, { "id": "8", "ref": "#8", "title": "Old", "url": "https://github.com/acme/app/issues/8" }])
        );
        assert_eq!(value["meta"], json!({ "repo": "acme/app" }));
    }

    #[test]
    fn the_repo_comes_from_the_remote_before_gh_and_is_looked_up_once() {
        let issues = build_issues(Value::Null);
        let runner = scripted(|cmd| match to_args(cmd)[0].as_str() {
            "remote" => "git@github.com:acme/app.git\n".to_owned(),
            _ => "[]".to_owned(),
        });
        issues.fetch_reviews(&runner, get_now()).unwrap();
        issues.fetch_reviews(&runner, get_now()).unwrap();
        let firsts: Vec<String> = runner
            .seen
            .lock()
            .unwrap()
            .iter()
            .map(|cmd| to_args(cmd)[0].clone())
            .collect();
        assert_eq!(firsts, ["remote", "pr", "pr"]);

        let issues = build_issues(Value::Null);
        let runner = scripted(|cmd| match to_args(cmd)[0].as_str() {
            "remote" => "https://gitlab.com/acme/app.git\n".to_owned(),
            "repo" => "acme/mirror\n".to_owned(),
            _ => "[]".to_owned(),
        });
        let value = issues.fetch_reviews(&runner, get_now()).unwrap();
        assert_eq!(value["meta"], json!({ "repo": "acme/mirror" }));
        let seen = runner.seen.lock().unwrap();
        let order: Vec<&str> = seen
            .iter()
            .map(|cmd| cmd.program().to_str().unwrap())
            .collect();
        assert_eq!(order, ["git", "gh", "gh"]);
    }

    #[test]
    fn github_remotes_give_the_repo() {
        assert_eq!(
            parse_github_remote("git@github.com:acme/app.git\n").as_deref(),
            Some("acme/app")
        );
        assert_eq!(
            parse_github_remote("https://github.com/acme/app").as_deref(),
            Some("acme/app")
        );
        assert_eq!(parse_github_remote("https://gitlab.com/acme/app"), None);
    }
}
