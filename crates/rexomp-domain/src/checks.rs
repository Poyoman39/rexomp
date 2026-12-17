use serde::{Deserialize, Serialize};

const PASSED: [&str; 3] = ["SUCCESS", "NEUTRAL", "SKIPPED"];
const FAILED: [&str; 5] = [
    "FAILURE",
    "ERROR",
    "CANCELLED",
    "TIMED_OUT",
    "ACTION_REQUIRED",
];

pub fn is_review_cleared(review_decision: &str) -> bool {
    matches!(review_decision, "APPROVED" | "")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CheckState {
    Passed,
    Failed,
    Pending,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Checks {
    pub passed: usize,
    pub failed: usize,
    pub total: usize,
}

impl Checks {
    pub fn tally<'a>(results: impl IntoIterator<Item = &'a str>) -> Checks {
        results
            .into_iter()
            .fold(Checks::default(), |checks, result| Checks {
                passed: checks.passed + usize::from(PASSED.contains(&result)),
                failed: checks.failed + usize::from(FAILED.contains(&result)),
                total: checks.total + 1,
            })
    }

    pub fn state(self) -> CheckState {
        if self.failed > 0 {
            CheckState::Failed
        } else if self.passed == self.total {
            CheckState::Passed
        } else {
            CheckState::Pending
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_wins_over_pending_and_no_check_counts_as_passed() {
        let failed = Checks::tally(["SUCCESS", "", "TIMED_OUT"]);
        assert_eq!(
            (failed, failed.state()),
            (
                Checks {
                    passed: 1,
                    failed: 1,
                    total: 3
                },
                CheckState::Failed
            )
        );
        assert_eq!(
            Checks::tally(["SUCCESS", "IN_PROGRESS"]).state(),
            CheckState::Pending
        );
        assert_eq!(
            Checks::tally(["SUCCESS", "NEUTRAL", "SKIPPED"]).state(),
            CheckState::Passed
        );
        assert_eq!(Checks::tally([]).state(), CheckState::Passed);
    }
}
