use crate::Result;
use crate::issue::{Issue, Origin, PanelSource};
use crate::process::run;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Pr {
    pub number: u64,
    pub url: String,
    state: String,
    is_draft: bool,
    review_decision: Option<String>,
    #[serde(default)]
    status_check_rollup: Vec<Check>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Check {
    conclusion: Option<String>,
    state: Option<String>,
}

impl Check {
    fn result(&self) -> &str {
        self.conclusion
            .as_deref()
            .filter(|conclusion| !conclusion.is_empty())
            .or(self.state.as_deref())
            .unwrap_or("")
    }
}

pub fn pr(selector: &str) -> Option<Pr> {
    serde_json::from_str(
        &run(
            "gh",
            &[
                "pr",
                "view",
                selector,
                "--json",
                "number,url,state,isDraft,reviewDecision,statusCheckRollup",
            ],
        )
        .ok()?,
    )
    .ok()
}

#[derive(Deserialize, Clone)]
pub struct Thread {
    pub path: String,
    pub line: Option<u64>,
    pub comments: Vec<String>,
}

const REVIEW_THREADS: &str = "query($owner: String!, $name: String!, $number: Int!) { repository(owner: $owner, name: $name) { pullRequest(number: $number) { reviewThreads(first: 100) { nodes { isResolved path line comments(first: 100) { nodes { body } } } } } } }";

pub fn get_unresolved_threads(number: u64) -> Vec<Thread> {
    run(
        "gh",
        &[
            "api",
            "graphql",
            "-F",
            "owner={owner}",
            "-F",
            "name={repo}",
            "-F",
            &format!("number={number}"),
            "-f",
            &format!("query={REVIEW_THREADS}"),
            "--jq",
            "[.data.repository.pullRequest.reviewThreads.nodes[] | select(.isResolved | not) | {path, line, comments: [.comments.nodes[].body]}]",
        ],
    )
    .ok()
    .and_then(|output| serde_json::from_str(&output).ok())
    .unwrap_or_default()
}

#[derive(Deserialize)]
struct Linked {
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Assigned {
    number: u64,
    title: String,
    url: String,
    #[serde(default)]
    closed_by_pull_requests_references: Vec<Linked>,
}

pub struct Issues<'a>(pub &'a str);

impl PanelSource for Issues<'_> {
    type Item = (Issue, Option<String>);

    fn get_heading(&self) -> String {
        format!("GitHub · {}", self.0)
    }

    fn list(&self) -> Result<Vec<(Issue, Option<String>)>> {
        let assigned: Vec<Assigned> = serde_json::from_str(&run(
            "gh",
            &[
                "issue",
                "list",
                "--repo",
                self.0,
                "--assignee",
                "@me",
                "--state",
                "open",
                "--json",
                "number,title,url,closedByPullRequestsReferences",
            ],
        )?)?;
        Ok(assigned
            .into_iter()
            .map(|issue| {
                let linked = issue
                    .closed_by_pull_requests_references
                    .into_iter()
                    .next()
                    .map(|linked| linked.url);
                (
                    Issue {
                        id: issue.url.clone(),
                        title: format!("#{} {}", issue.number, issue.title),
                        url: issue.url,
                        source: Origin::Github,
                    },
                    linked,
                )
            })
            .collect())
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Author {
    pub login: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub head_ref_name: String,
    pub author: Author,
}

pub struct ReviewRequests<'a>(pub &'a str);

impl PanelSource for ReviewRequests<'_> {
    type Item = ReviewRequest;

    fn get_heading(&self) -> String {
        "Review requests".to_owned()
    }

    fn list(&self) -> Result<Vec<ReviewRequest>> {
        Ok(serde_json::from_str(&run(
            "gh",
            &[
                "pr",
                "list",
                "--repo",
                self.0,
                "--search",
                "review-requested:@me",
                "--state",
                "open",
                "--json",
                "number,title,url,headRefName,author",
            ],
        )?)?)
    }
}

impl Pr {
    pub fn is_merged(&self) -> bool {
        self.state == "MERGED"
    }

    pub fn to_compact(&self) -> String {
        let review = match self.review_decision.as_deref() {
            Some("APPROVED") => " · review ✓",
            Some("CHANGES_REQUESTED") => " · review ✗",
            _ => "",
        };
        let checks = self
            .to_checks()
            .map(|checks| format!(" · {checks}"))
            .unwrap_or_default();
        format!(
            "#{} {}{review}{checks}",
            self.number,
            self.state.to_lowercase()
        )
    }

    fn to_checks(&self) -> Option<&'static str> {
        let results: Vec<&str> = self.status_check_rollup.iter().map(Check::result).collect();
        (!results.is_empty()).then(|| {
            if results.iter().any(|result| {
                matches!(
                    *result,
                    "FAILURE" | "ERROR" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED"
                )
            }) {
                "checks ✖"
            } else if results
                .iter()
                .all(|result| matches!(*result, "SUCCESS" | "NEUTRAL" | "SKIPPED"))
            {
                "checks ✔"
            } else {
                "checks …"
            }
        })
    }

    pub fn summary(&self) -> String {
        let review = self
            .review_decision
            .as_deref()
            .filter(|decision| !decision.is_empty())
            .map(|decision| format!("review: {}", decision.to_lowercase().replace('_', " ")));
        let checks = self.to_checks();
        [
            Some(format!("PR #{} {}", self.number, self.state.to_lowercase())),
            self.is_draft.then(|| "draft".to_owned()),
            review,
            checks.map(str::to_owned),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }
}
