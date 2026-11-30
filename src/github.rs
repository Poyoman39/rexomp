use crate::run;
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

pub fn pr(branch: &str) -> Option<Pr> {
    serde_json::from_str(
        &run(
            "gh",
            &[
                "pr",
                "view",
                branch,
                "--json",
                "number,url,state,isDraft,reviewDecision,statusCheckRollup",
            ],
        )
        .ok()?,
    )
    .ok()
}

impl Pr {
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
