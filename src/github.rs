use crate::notion::Ticket;
use crate::{Result, run};
use serde::Deserialize;

#[derive(Deserialize, Clone)]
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

#[derive(Deserialize, Clone)]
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

#[derive(Deserialize)]
struct Linked {
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Issue {
    number: u64,
    title: String,
    url: String,
    #[serde(default)]
    closed_by_pull_requests_references: Vec<Linked>,
}

pub fn issues(repo: &str) -> Result<Vec<(Ticket, Option<Pr>)>> {
    let issues: Vec<Issue> = serde_json::from_str(&run(
        "gh",
        &[
            "issue",
            "list",
            "--repo",
            repo,
            "--assignee",
            "@me",
            "--state",
            "open",
            "--json",
            "number,title,url,closedByPullRequestsReferences",
        ],
    )?)?;
    Ok(issues
        .into_iter()
        .map(|issue| {
            let linked = issue
                .closed_by_pull_requests_references
                .first()
                .and_then(|linked| pr(&linked.url));
            (
                Ticket {
                    id: issue.url.clone(),
                    title: format!("#{} {}", issue.number, issue.title),
                    url: issue.url,
                },
                linked,
            )
        })
        .collect())
}

#[derive(Deserialize, Clone)]
pub struct Author {
    pub login: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub head_ref_name: String,
    pub author: Author,
}

pub fn get_review_requests(repo: &str) -> Result<Vec<ReviewRequest>> {
    Ok(serde_json::from_str(&run(
        "gh",
        &[
            "pr",
            "list",
            "--repo",
            repo,
            "--search",
            "review-requested:@me",
            "--state",
            "open",
            "--json",
            "number,title,url,headRefName,author",
        ],
    )?)?)
}

impl Pr {
    pub fn to_compact(&self) -> String {
        let review = match self.review_decision.as_deref() {
            Some("APPROVED") => " · review ✓",
            Some("CHANGES_REQUESTED") => " · review ✗",
            _ => "",
        };
        format!("#{} {}{review}", self.number, self.state.to_lowercase())
    }

    pub fn summary(&self) -> String {
        let review = self
            .review_decision
            .as_deref()
            .filter(|decision| !decision.is_empty())
            .map(|decision| format!("review: {}", decision.to_lowercase().replace('_', " ")));
        let results: Vec<&str> = self.status_check_rollup.iter().map(Check::result).collect();
        let checks = (!results.is_empty()).then(|| {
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
        });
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
