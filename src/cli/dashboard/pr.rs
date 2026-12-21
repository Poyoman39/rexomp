use std::path::Path;

use rexomp_client::lifecycle::TabFiles;
use rexomp_domain::checks::{CheckState, Checks, is_review_cleared};
use rexomp_domain::ports::{Pr, PrState, Rex};
use rexomp_domain::state::RexompTab;
use rexomp_tui::data::SourceData;
use serde_json::{Value, json};

use super::host::DashHost;
use crate::cli::shared::Shared;

impl DashHost {
    /// The rexompTab's PR from the shared PR cache, and its unresolved review threads; none in
    /// place.
    pub(super) fn rexomp_tab_pr(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        if rexomp_tab.in_place {
            return Ok(Self::meta(json!({"checked": false})));
        }
        let cwd = Path::new(&rexomp_tab.worktree);
        let entries = self.worktree_entries();
        let branch = rexomp_tab.current_branch(&entries);
        let Some(cached) = self.prs().remove(branch) else {
            return Ok(Self::meta(json!({"checked": false})));
        };
        let Some(pr) = cached else {
            self.rename_window(&rexomp_tab, None);
            return Ok(Self::meta(json!({"checked": true, "badge": "no PR"})));
        };
        let number = pr.number;
        let state = pr.state.as_str().to_lowercase();
        self.rename_window(&rexomp_tab, Self::get_pr_emoji(&pr, self.tab_pr_emoji));
        let (checks, checks_title) = Self::build_checks(pr.checks);
        let review = Some(pr.review_decision.as_str())
            .filter(|d| !d.is_empty())
            .map(|d| format!("review: {}", d.to_lowercase().replace('_', " ")));
        let summary = [
            Some(format!("PR #{number} {state}")),
            pr.is_draft.then(|| "draft".to_owned()),
            review,
            checks.map(str::to_owned),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let feedbacks = self.get_pr_feedbacks(cwd, &pr)?;
        let (threads, comments, review_message) = Self::build_review(&feedbacks);
        let rows = Self::build_feedbacks(&feedbacks, &rexomp_tab.worktree, jiff::Timestamp::now());
        let open = rows
            .iter()
            .filter(|r| r["tone"] == "open" || r["tone"] == "blocking")
            .count();
        let total = rows.len();
        Ok(SourceData {
            meta: Self::meta(json!({
                "checked": true, "number": number, "url": pr.url, "title": pr.title, "state": state,
                "summary": summary, "checks": checks, "checks_title": checks_title, "badge": summary,
                "threads": threads, "comments": comments, "review_message": review_message,
                "feedbacks_open": open, "feedbacks_total": total, "feedbacks_plural": total != 1,
            }))
            .meta,
            ..Self::records(rows)
        })
    }

    fn get_pr_feedbacks(&self, cwd: &Path, pr: &Pr) -> Result<Value, String> {
        self.pr_feedbacks.get(pr.number, pr.updated_at.clone(), || {
            self.gh
                .pr_feedbacks(cwd, pr.number)
                .map_err(|e| e.to_string())
        })
    }

    fn get_pr_emoji(pr: &Pr, tab_pr_emoji: bool) -> Option<&'static str> {
        let approved = is_review_cleared(&pr.review_decision);
        match (pr.state, pr.checks.state()) {
            (PrState::Merged, _) => Some("🔀"),
            (PrState::Open, CheckState::Pending) => Some("⏳"),
            (PrState::Open, CheckState::Passed) if !pr.is_draft && approved => Some("✅"),
            _ => None,
        }
        .filter(|_| tab_pr_emoji)
    }

    fn rename_window(&self, rexomp_tab: &RexompTab, emoji: Option<&str>) {
        let (Some(session), Some(window)) = (&rexomp_tab.rex_session, &rexomp_tab.window) else {
            return;
        };
        let label = TabFiles::label(
            &rexomp_tab.kind,
            &rexomp_tab.title,
            rexomp_tab.parent.is_some(),
            emoji,
        );
        let mut last = self.window_label.lock().unwrap_or_else(|e| e.into_inner());
        if last.as_deref() != Some(label.as_str())
            && self.rex.window_rename(session, window, &label).is_ok()
        {
            *last = Some(label);
        }
    }

    pub(super) fn build_checks(checks: Checks) -> (Option<&'static str>, Option<String>) {
        (checks.total > 0)
            .then(|| match checks.state() {
                CheckState::Failed => ("checks ✖", "checks ❌".to_owned()),
                CheckState::Passed => ("checks ✔", "checks ✅".to_owned()),
                CheckState::Pending => (
                    "checks …",
                    format!("checks ⏳ {}/{}", checks.passed, checks.total),
                ),
            })
            .unzip()
    }

    pub(super) fn build_review(feedbacks: &Value) -> (usize, usize, Option<String>) {
        let viewer = feedbacks["viewer"].as_str().unwrap_or_default();
        let threads: Vec<(String, Vec<String>)> = feedbacks["threads"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| matches!(Self::classify_thread(t, viewer).1, "open" | "blocking"))
            .map(|t| {
                let comments = Self::get_comments(t)
                    .iter()
                    .filter_map(|c| c["body"].as_str().map(str::to_owned))
                    .collect();
                (Self::get_place(t), comments)
            })
            .collect();
        let comments = threads.iter().map(|t| t.1.len()).sum();
        let review_message = (!threads.is_empty()).then(|| {
            let text = threads
                .iter()
                .flat_map(|(place, comments)| {
                    comments
                        .iter()
                        .map(move |c| format!("{place}: {}", Shared::collapse_whitespace(c)))
                })
                .collect::<Vec<_>>()
                .join(" · ");
            format!("Fix these unresolved review comments on the pull request: {text}")
        });
        (threads.len(), comments, review_message)
    }

    fn get_comments(thread: &Value) -> &[Value] {
        thread["comments"]["nodes"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    fn get_place(thread: &Value) -> String {
        let path = thread["path"].as_str().unwrap_or_default();
        thread["line"]
            .as_u64()
            .map_or_else(|| path.to_owned(), |line| format!("{path}:{line}"))
    }

    fn get_login(node: &Value) -> String {
        format!("@{}", node["author"]["login"].as_str().unwrap_or_default())
    }

    fn parse_pullpo_badge(body: &str) -> Option<(&str, Option<&str>, &str)> {
        const LABELS: [&str; 8] = [
            "praise",
            "nitpick",
            "suggestion",
            "todo",
            "issue",
            "question",
            "thought",
            "chore",
        ];
        const DECORATIONS: [&str; 3] = ["non-blocking", "blocking", "if-minor"];
        let (inner, after) = body
            .trim_start()
            .strip_prefix("[![")?
            .split_once("](https://img.shields.io/badge/")?;
        let (_, after) = after.split_once(")](https://pullpo.io/cc?")?;
        let (_, rest) = after.split_once(')')?;
        let (label, decoration) = inner
            .strip_suffix(')')
            .and_then(|i| i.split_once('('))
            .map_or((inner, None), |(label, decoration)| {
                (label, Some(decoration))
            });
        (LABELS.contains(&label) && decoration.is_none_or(|d| DECORATIONS.contains(&d)))
            .then_some((label, decoration, rest))
    }

    pub(super) fn classify_thread(thread: &Value, viewer: &str) -> (&'static str, &'static str) {
        let comments = Self::get_comments(thread);
        let blocking = || {
            comments
                .first()
                .is_some_and(|c| c["pullRequestReview"]["state"] == "CHANGES_REQUESTED")
                || comments.iter().any(|c| {
                    Self::parse_pullpo_badge(c["body"].as_str().unwrap_or_default())
                        .is_some_and(|(_, decoration, _)| decoration == Some("blocking"))
                })
        };
        let answered = comments
            .last()
            .is_some_and(|c| c["author"]["login"].as_str() == Some(viewer));
        if thread["isResolved"] == true {
            ("resolved", "resolved")
        } else if thread["isOutdated"] == true {
            ("outdated", "outdated")
        } else if blocking() {
            (if answered { "answered" } else { "blocking" }, "blocking")
        } else if answered {
            ("answered", "answered")
        } else {
            ("open", "open")
        }
    }

    pub(super) fn classify_review(review: &Value) -> Option<&'static str> {
        (review["state"] == "CHANGES_REQUESTED"
            && !review["body"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .is_empty())
        .then_some("blocking")
    }

    fn build_feedback(
        (status, tone): (&str, &str),
        last: &Value,
        author: &Value,
        place: &str,
        file: Option<String>,
        conversation: &str,
        now: jiff::Timestamp,
    ) -> Value {
        const ICONS: [(&str, &str); 5] = [
            ("open", "●"),
            ("answered", "↩"),
            ("resolved", "✓"),
            ("outdated", "◌"),
            ("blocking", "✖"),
        ];
        let icon = ICONS
            .iter()
            .find(|(s, _)| *s == status)
            .map(|(_, icon)| *icon);
        let body = last["body"].as_str().unwrap_or_default();
        let text = Self::parse_pullpo_badge(body).map_or_else(
            || Shared::collapse_whitespace(body),
            |(label, _, rest)| Shared::collapse_whitespace(&format!("[{label}] {rest}")),
        );
        let age = last["createdAt"]
            .as_str()
            .and_then(|at| at.parse::<jiff::Timestamp>().ok())
            .map(|at| now.as_second() - at.as_second());
        let location = if place.is_empty() {
            String::new()
        } else {
            format!(" at {place}")
        };
        let fix = format!(
            "Fix this pull request review thread {}{location}: {conversation} Prepare the fix as local uncommitted changes only: never commit, push or resolve the thread. If the comment does not apply, post instead a short, polite, factual reply on the thread with gh, ending with the line \"sent by Hercode Poirot via Rexomp\".",
            author["url"].as_str().unwrap_or_default()
        );
        json!({
            "status": status, "tone": tone, "icon": icon, "author": Self::get_login(author), "place": place,
            "file": file, "text": text, "age": age, "url": author["url"], "fix": fix,
        })
    }

    fn build_feedbacks(feedbacks: &Value, worktree: &str, now: jiff::Timestamp) -> Vec<Value> {
        const ORDER: [&str; 5] = ["blocking", "open", "answered", "outdated", "resolved"];
        let viewer = feedbacks["viewer"].as_str().unwrap_or_default();
        let threads = feedbacks["threads"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                let comments = Self::get_comments(t);
                let (first, last) = (comments.first()?, comments.last()?);
                let place = Self::get_place(t);
                let conversation = comments
                    .iter()
                    .map(|c| {
                        let body = c["body"].as_str().unwrap_or_default();
                        format!(
                            "{}: {}",
                            Self::get_login(c),
                            Shared::collapse_whitespace(body)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" · ");
                Some(Self::build_feedback(
                    Self::classify_thread(t, viewer),
                    last,
                    first,
                    &place,
                    Some(format!("{worktree}/{place}")),
                    &conversation,
                    now,
                ))
            });
        let reviews = feedbacks["reviews"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let status = Self::classify_review(r)?;
                let body = r["body"].as_str().unwrap_or_default();
                let conversation = format!(
                    "{}: {}",
                    Self::get_login(r),
                    Shared::collapse_whitespace(body)
                );
                Some(Self::build_feedback(
                    (status, status),
                    r,
                    r,
                    "",
                    None,
                    &conversation,
                    now,
                ))
            });
        let rows: Vec<Value> = threads.chain(reviews).collect();
        ORDER
            .iter()
            .flat_map(|tone| rows.iter().filter(|r| r["tone"] == *tone).cloned())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use rexomp_domain::checks::Checks;
    use rexomp_domain::ports::{Pr, PrState};

    use super::DashHost;

    fn build_merged_pr() -> Pr {
        Pr {
            number: 9,
            state: PrState::Merged,
            url: String::new(),
            title: String::new(),
            head: String::new(),
            is_draft: false,
            review_decision: String::new(),
            updated_at: String::new(),
            checks: Checks::default(),
        }
    }

    #[test]
    fn tab_pr_emoji_off_drops_the_emoji() {
        let pr = build_merged_pr();
        assert_eq!(DashHost::get_pr_emoji(&pr, true), Some("🔀"));
        assert_eq!(DashHost::get_pr_emoji(&pr, false), None);
    }

    #[test]
    fn ready_pr_without_required_review_gets_the_emoji() {
        let pr = Pr {
            state: PrState::Open,
            checks: Checks::tally(["SUCCESS"]),
            ..build_merged_pr()
        };
        let changes_requested = Pr {
            review_decision: "CHANGES_REQUESTED".to_owned(),
            ..pr.clone()
        };
        assert_eq!(DashHost::get_pr_emoji(&pr, true), Some("✅"));
        assert_eq!(DashHost::get_pr_emoji(&changes_requested, true), None);
    }
}
