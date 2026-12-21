//! Wrap rules (§8): refusals before the point of no return change nothing; after it, best-effort
//! steps run in order, each recorded, so any later run resumes where one stopped.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::ports::{PortResult, Pr, PrState};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WrapResult {
    Success,
    Cancelled,
    Error,
}

impl WrapResult {
    pub fn as_str(self) -> &'static str {
        match self {
            WrapResult::Success => "success",
            WrapResult::Cancelled => "cancelled",
            WrapResult::Error => "error",
        }
    }
}

impl fmt::Display for WrapResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for WrapResult {
    type Err = String;

    fn from_str(text: &str) -> Result<WrapResult, String> {
        match text {
            "success" => Ok(WrapResult::Success),
            "cancelled" => Ok(WrapResult::Cancelled),
            "error" => Ok(WrapResult::Error),
            other => Err(format!(
                "invalid result {other:?}: use success, cancelled or error"
            )),
        }
    }
}

/// Steps after the point of no return, in order: the ping never waits for filesystem cleanup.
/// Closing the rexompTab's own pane is not recorded: it always comes last and may end the process
/// running the wrap.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WrapStep {
    Registry,
    DoneLog,
    Ping,
    Worktree,
    Leftovers,
    /// After `Worktree`: git refuses to delete a branch checked out in a worktree.
    Branch,
    Cleanup,
    /// `post_wrap` plugin hooks (§16.4): tracker transitions.
    Hooks,
    SyncMain,
}

impl WrapStep {
    pub const ALL: [WrapStep; 9] = [
        WrapStep::Registry,
        WrapStep::DoneLog,
        WrapStep::Ping,
        WrapStep::Worktree,
        WrapStep::Leftovers,
        WrapStep::Branch,
        WrapStep::Cleanup,
        WrapStep::Hooks,
        WrapStep::SyncMain,
    ];

    pub fn name(self) -> &'static str {
        match self {
            WrapStep::Registry => "mark wrapped",
            WrapStep::DoneLog => "done log",
            WrapStep::Ping => "ping the master",
            WrapStep::Worktree => "remove the worktree",
            WrapStep::Leftovers => "remove leftovers",
            WrapStep::Branch => "delete the local branch",
            WrapStep::Cleanup => "clean up state",
            WrapStep::Hooks => "post_wrap hooks",
            WrapStep::SyncMain => "sync-main",
        }
    }

    /// The git steps: removing the tab's worktree and branch, then syncing the main checkout. An
    /// in-place tab records them done without doing anything, so resume is the same for every tab.
    pub fn needs_worktree(self) -> bool {
        matches!(
            self,
            WrapStep::Worktree | WrapStep::Leftovers | WrapStep::Branch | WrapStep::SyncMain
        )
    }
}

/// A refusal: nothing changed, no ping sent. `code` is the exit code: 1 error, 2 for what the
/// agent must resolve with the user.
#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
#[error("wrap refused at {step}: {reason}; no ping sent")]
pub struct WrapRefusal {
    pub step: &'static str,
    pub reason: String,
    pub code: u8,
}

impl WrapRefusal {
    pub fn new(step: &'static str, code: u8, reason: impl Into<String>) -> WrapRefusal {
        WrapRefusal {
            step,
            reason: reason.into(),
            code,
        }
    }
}

pub struct Wrap;

impl Wrap {
    /// §8.2 step 4: a `success` needs the PR merged or absent. gh failing only warns.
    pub fn check_pr(
        result: WrapResult,
        pr: &PortResult<Option<Pr>>,
    ) -> Result<Option<String>, WrapRefusal> {
        if result != WrapResult::Success {
            return Ok(None);
        }
        match pr {
            Ok(Some(Pr {
                number,
                state: PrState::Open,
                ..
            })) => Err(WrapRefusal::new(
                "pr",
                2,
                format!("PR #{number} is still open: merge it, or wrap with --result cancelled"),
            )),
            Ok(Some(Pr {
                number,
                state: PrState::Closed,
                ..
            })) => Err(WrapRefusal::new(
                "pr",
                2,
                format!("PR #{number} was closed without merge: use --result cancelled"),
            )),
            Ok(_) => Ok(None),
            Err(error) => Ok(Some(format!(
                "could not check the PR ({error}); continuing"
            ))),
        }
    }

    /// §8.2 step 5: unpushed commits refuse, unless gh says the PR is merged (squash merges leave
    /// the branch's commits on no remote). Without an answer from gh, refuse rather than lose work.
    pub fn check_unpushed(
        unpushed: &[String],
        merged: impl FnOnce() -> PortResult<bool>,
    ) -> Result<(), WrapRefusal> {
        if unpushed.is_empty() {
            return Ok(());
        }
        match merged() {
            Ok(true) => Ok(()),
            Ok(false) => Err(WrapRefusal::new(
                "unpushed",
                2,
                format!(
                    "{} unpushed commit(s):\n{}\npush them, or wrap with --result cancelled after the user agrees",
                    unpushed.len(),
                    unpushed.join("\n")
                ),
            )),
            Err(error) => Err(WrapRefusal::new(
                "unpushed",
                2,
                format!("could not confirm the PR is merged (gh: {error}); retry or push"),
            )),
        }
    }

    /// Whether gh's answer means merged; `Err` passes through so the caller refuses.
    pub fn merged(pr: PortResult<Option<Pr>>) -> PortResult<bool> {
        pr.map(|pr| pr.is_some_and(|pr| pr.state == PrState::Merged))
    }

    /// Steps not yet recorded, in order.
    pub fn pending(done: &[WrapStep]) -> Vec<WrapStep> {
        WrapStep::ALL
            .into_iter()
            .filter(|step| !done.contains(step))
            .collect()
    }

    /// One done-log line (§8.3 step 5), citing the summary at `summary`.
    pub fn done_line(
        date: &str,
        slug: &str,
        kind: &str,
        title: &str,
        result: WrapResult,
        pr: Option<u64>,
        summary: &str,
    ) -> String {
        let pr = pr.map(|n| format!(" — PR #{n}")).unwrap_or_default();
        format!("{date} {slug} [{kind}] {title} — {result}{pr} — {summary}")
    }

    /// A parent's summary must cite each of its children by slug (§8, child tabs). Matching is
    /// case-insensitive and whole-slug: `c1` is not cited by `c10`.
    pub fn check_children_cited(summary: &str, children: &[&str]) -> Result<(), WrapRefusal> {
        let text = summary.to_lowercase();
        let missing: Vec<&str> = children
            .iter()
            .copied()
            .filter(|slug| !Self::cites(&text, slug))
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        Err(WrapRefusal::new(
            "summary",
            2,
            format!(
                "the summary does not cite these children: {}; name each one with its result",
                missing.join(", ")
            ),
        ))
    }

    fn cites(text: &str, slug: &str) -> bool {
        let inside = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
        text.match_indices(slug).any(|(at, _)| {
            let before = text[..at].chars().next_back();
            let after = text[at + slug.len()..].chars().next();
            !before.is_some_and(inside)
                && !after.is_some_and(|c| c.is_ascii_alphanumeric() || "_-".contains(c))
        })
    }

    /// The summary of a child wrapped by its parent's cascade without one of its own.
    pub fn cascade_summary(parent: &str) -> String {
        format!("Result: cancelled\n\nWrapped with its parent {parent}; work not finished here.\n")
    }
}

#[cfg(test)]
mod tests {
    use super::{Wrap, WrapResult, WrapStep};
    use crate::checks::Checks;
    use crate::ports::{PortError, Pr, PrState};

    fn pr(state: PrState) -> Pr {
        Pr {
            number: 7,
            state,
            url: String::new(),
            title: String::new(),
            head: String::new(),
            is_draft: false,
            review_decision: String::new(),
            updated_at: String::new(),
            checks: Checks::default(),
        }
    }

    fn timeout() -> PortError {
        PortError::Timeout {
            cmd: "gh".to_owned(),
            after_ms: 5000,
        }
    }

    #[test]
    fn a_success_needs_the_pr_merged_or_absent_and_gh_failing_only_warns() {
        let ok = WrapResult::Success;
        assert_eq!(
            Wrap::check_pr(ok, &Ok(Some(pr(PrState::Open))))
                .unwrap_err()
                .code,
            2
        );
        let closed = Wrap::check_pr(ok, &Ok(Some(pr(PrState::Closed)))).unwrap_err();
        assert!(closed.reason.contains("closed without merge"));
        assert_eq!(Wrap::check_pr(ok, &Ok(Some(pr(PrState::Merged)))), Ok(None));
        assert_eq!(Wrap::check_pr(ok, &Ok(None)), Ok(None));
        assert!(Wrap::check_pr(ok, &Err(timeout())).unwrap().is_some());
        let open = Ok(Some(pr(PrState::Open)));
        assert_eq!(Wrap::check_pr(WrapResult::Cancelled, &open), Ok(None));
    }

    #[test]
    fn unpushed_commits_refuse_unless_merged() {
        let commits = ["abc fix".to_owned()];
        assert!(Wrap::check_unpushed(&[], || unreachable!()).is_ok());
        assert!(Wrap::check_unpushed(&commits, || Ok(true)).is_ok());
        assert_eq!(
            Wrap::check_unpushed(&commits, || Ok(false))
                .unwrap_err()
                .code,
            2
        );
        let unsure = Wrap::check_unpushed(&commits, || Err(timeout())).unwrap_err();
        assert!(unsure.reason.contains("could not confirm"));
        assert_eq!(Wrap::merged(Ok(Some(pr(PrState::Merged)))), Ok(true));
        assert_eq!(Wrap::merged(Ok(None)), Ok(false));
    }

    #[test]
    fn steps_resume_in_order() {
        assert_eq!(Wrap::pending(&[]), WrapStep::ALL);
        assert_eq!(
            Wrap::pending(&[WrapStep::DoneLog, WrapStep::Registry]),
            WrapStep::ALL[2..]
        );
        // A wrap committed before the `worktree` step existed resumes it first.
        assert_eq!(
            Wrap::pending(&[WrapStep::Leftovers, WrapStep::Branch, WrapStep::Cleanup]),
            [
                WrapStep::Registry,
                WrapStep::DoneLog,
                WrapStep::Ping,
                WrapStep::Worktree,
                WrapStep::Hooks,
                WrapStep::SyncMain
            ]
        );
        assert_eq!("cancelled".parse::<WrapResult>(), Ok(WrapResult::Cancelled));
        assert!("ok".parse::<WrapResult>().is_err());
        assert_eq!(
            Wrap::done_line(
                "2026-12-01",
                "x",
                "Fix",
                "Login",
                WrapResult::Success,
                Some(3),
                "summaries/x.md"
            ),
            "2026-12-01 x [Fix] Login — success — PR #3 — summaries/x.md"
        );
    }

    #[test]
    fn a_parent_summary_cites_every_child_by_whole_slug() {
        let summary = "Result: success\n\nShipped via C1 (PR #4) and summaries/p/c2.md.\n";
        assert_eq!(Wrap::check_children_cited(summary, &["c1", "c2"]), Ok(()));
        let refusal = Wrap::check_children_cited(summary, &["c1", "c", "c2-b", "c3"]).unwrap_err();
        assert_eq!(refusal.code, 2);
        assert!(refusal.reason.contains("c, c2-b, c3"), "{}", refusal.reason);
        assert!(Wrap::check_children_cited("see c10", &["c1"]).is_err());
        assert_eq!(Wrap::check_children_cited("", &[]), Ok(()));
    }
}
