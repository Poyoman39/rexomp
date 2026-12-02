//! gh port of rexomp (architecture §8.2): the domain's [`Gh`] over the gh CLI, 5 s deadline.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rexomp_domain::ports::{Gh, PortError, PortResult, Pr};
use rexomp_domain::trigger::Event;
use rexomp_exec::{Cmd, ExecError, Runner, System};
use serde_json::Value;

pub struct GhCli {
    runner: Arc<dyn Runner>,
    deadline: Duration,
}

impl GhCli {
    /// §12.1.
    pub const DEADLINE: Duration = Duration::from_secs(5);

    pub fn new(deadline: Duration) -> GhCli {
        GhCli::with_runner(Arc::new(System), deadline)
    }

    pub fn with_runner(runner: Arc<dyn Runner>, deadline: Duration) -> GhCli {
        GhCli { runner, deadline }
    }

    /// The command line for `branch`, refused for a name gh would resolve from the checkout.
    pub fn pr_list_cmd(&self, repo: &Path, branch: &str) -> PortResult<Cmd> {
        if branch.is_empty() || branch == "HEAD" || branch.starts_with('-') {
            return Err(PortError::Refused(format!(
                "gh pr lookup needs a branch name, not {branch:?}"
            )));
        }
        Ok(self
            .gh(repo)
            .args([
                "pr", "list", "--head", branch, "--state", "all", "--limit", "1",
            ])
            .args(["--json", "number,state,url,title"]))
    }

    pub fn pr_activity_cmd(&self, repo: &Path) -> Cmd {
        self.gh(repo).args([
            "pr",
            "list",
            "--author",
            "@me",
            "--state",
            "open",
            "--limit",
            "100",
            "--json",
            "number,title,url,author,reviews,comments",
        ])
    }

    fn gh(&self, repo: &Path) -> Cmd {
        Cmd::new("gh", self.deadline)
            .cwd(repo)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("NO_COLOR", "1")
    }

    pub fn pr_activity(&self, repo: &Path) -> PortResult<Vec<Event>> {
        let cmd = self.pr_activity_cmd(repo);
        Self::parse_activity(&cmd.to_string(), &self.stdout(&cmd)?)
    }

    pub fn parse_activity(cmd: &str, stdout: &str) -> PortResult<Vec<Event>> {
        let prs: Vec<Value> = serde_json::from_str(stdout).map_err(|error| PortError::Parse {
            cmd: cmd.to_owned(),
            reason: error.to_string(),
        })?;
        Ok(prs.iter().flat_map(to_activity).collect())
    }

    fn stdout(&self, cmd: &Cmd) -> PortResult<String> {
        let output = self.runner.run(cmd).map_err(|error| match error {
            ExecError::Timeout { cmd, after } => PortError::Timeout {
                cmd,
                after_ms: u64::try_from(after.as_millis()).unwrap_or(u64::MAX),
            },
            ExecError::Spawn { cmd, source } => PortError::Unavailable {
                cmd,
                reason: source.to_string(),
            },
        })?;
        if output.success() {
            Ok(output.stdout)
        } else {
            Err(PortError::Failed {
                cmd: cmd.to_string(),
                code: output.code,
                stderr: output.stderr.trim().to_owned(),
            })
        }
    }

    pub fn parse(cmd: &str, stdout: &str) -> PortResult<Option<Pr>> {
        let prs: Vec<Pr> = serde_json::from_str(stdout).map_err(|error| PortError::Parse {
            cmd: cmd.to_owned(),
            reason: error.to_string(),
        })?;
        Ok(prs.into_iter().next())
    }
}

impl Gh for GhCli {
    fn pr_for_branch(&self, repo: &Path, branch: &str) -> PortResult<Option<Pr>> {
        let cmd = self.pr_list_cmd(repo, branch)?;
        Self::parse(&cmd.to_string(), &self.stdout(&cmd)?)
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn to_activity(pr: &Value) -> Vec<Event> {
    let number = pr["number"].as_u64().unwrap_or_default().to_string();
    let (title, pr_url, owner) = (
        text(&pr["title"]),
        text(&pr["url"]),
        text(&pr["author"]["login"]),
    );
    let reviews = pr["reviews"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|review| {
            (
                "review",
                review,
                text(&review["state"]).to_lowercase().replace('_', " "),
            )
        });
    let comments = pr["comments"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|comment| ("comment", comment, String::new()));
    reviews
        .chain(comments)
        .filter(|(_, item, state)| {
            text(&item["author"]["login"]) != owner
                && state != "pending"
                && item["id"].as_str().is_some_and(|id| !id.is_empty())
        })
        .map(|(kind, item, state)| {
            let author = text(&item["author"]["login"]);
            let url = item["url"]
                .as_str()
                .filter(|url| !url.is_empty())
                .map_or_else(|| pr_url.clone(), str::to_owned);
            let what = if state.is_empty() {
                kind.to_owned()
            } else {
                format!("{kind} ({state})")
            };
            let fields = [
                ("number", number.clone()),
                ("title", title.clone()),
                ("url", url.clone()),
                ("pr_url", pr_url.clone()),
                ("author", author.clone()),
                ("kind", kind.to_owned()),
                ("state", state),
                ("body", text(&item["body"])),
            ]
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect::<BTreeMap<_, _>>();
            Event {
                id: format!("{kind}:{}", text(&item["id"])),
                summary: format!("{what} by @{author} on PR #{number} \"{title}\""),
                url,
                fields,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use rexomp_domain::ports::{Gh, PortError, PrState};
    use rexomp_exec::{Cmd, ExecError, Output, Runner};

    use super::GhCli;

    /// Answers every command with the same result and records the command lines.
    struct Scripted {
        answer: fn(&Cmd) -> Result<Output, ExecError>,
        seen: Mutex<Vec<String>>,
    }

    impl Runner for Scripted {
        fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
            self.seen.lock().unwrap().push(cmd.to_string());
            (self.answer)(cmd)
        }
    }

    fn scripted(answer: fn(&Cmd) -> Result<Output, ExecError>) -> (GhCli, Arc<Scripted>) {
        let runner = Arc::new(Scripted {
            answer,
            seen: Mutex::new(Vec::new()),
        });
        (GhCli::with_runner(runner.clone(), GhCli::DEADLINE), runner)
    }

    fn stdout(text: &str) -> Result<Output, ExecError> {
        Ok(Output {
            code: 0,
            stdout: text.to_owned(),
            stderr: String::new(),
        })
    }

    #[test]
    fn looks_up_by_branch_name_and_reads_the_state() {
        let (cli, runner) = scripted(|_| {
            stdout(r#"[{"number":12,"state":"MERGED","url":"https://x/12","title":"T"}]"#)
        });
        let pr = cli
            .pr_for_branch(Path::new("/repo"), "feat/x")
            .unwrap()
            .unwrap();
        assert_eq!((pr.number, pr.state), (12, PrState::Merged));
        assert_eq!(
            runner.seen.lock().unwrap()[0],
            "gh pr list --head feat/x --state all --limit 1 --json number,state,url,title"
        );
        let (none, _) = scripted(|_| stdout("[]"));
        assert_eq!(none.pr_for_branch(Path::new("/repo"), "b").unwrap(), None);
    }

    #[test]
    fn head_and_empty_names_are_refused_before_running_gh() {
        let (cli, runner) = scripted(|_| stdout("[]"));
        for branch in ["HEAD", "", "--web"] {
            let error = cli.pr_for_branch(Path::new("/repo"), branch).unwrap_err();
            assert!(matches!(error, PortError::Refused(_)), "{branch}");
        }
        assert!(runner.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn timeouts_failures_and_bad_json_are_errors() {
        let (slow, _) = scripted(|cmd| {
            Err(ExecError::Timeout {
                cmd: cmd.to_string(),
                after: Duration::from_secs(5),
            })
        });
        let error = slow.pr_for_branch(Path::new("/r"), "b").unwrap_err();
        assert!(matches!(error, PortError::Timeout { after_ms: 5000, .. }));
        let (failing, _) = scripted(|_| {
            Ok(Output {
                code: 1,
                stdout: String::new(),
                stderr: "not logged in".to_owned(),
            })
        });
        assert!(
            failing
                .pr_for_branch(Path::new("/r"), "b")
                .unwrap_err()
                .to_string()
                .contains("not logged in")
        );
        let (garbled, _) = scripted(|_| stdout("<html>"));
        assert!(matches!(
            garbled.pr_for_branch(Path::new("/r"), "b"),
            Err(PortError::Parse { .. })
        ));
    }

    #[test]
    fn activity_on_my_prs_skips_my_own_and_pending_items() {
        let json = r#"[{"number":12,"title":"Fix login","url":"https://x/pull/12","author":{"login":"me"},
            "reviews":[
                {"id":"PRR_1","author":{"login":"bob"},"state":"CHANGES_REQUESTED","body":"nope"},
                {"id":"PRR_2","author":{"login":"me"},"state":"COMMENTED","body":"reply"},
                {"id":"PRR_3","author":{"login":"bob"},"state":"PENDING","body":""}],
            "comments":[{"id":"IC_1","author":{"login":"ann"},"body":"why?","url":"https://x/pull/12#issuecomment-1"}]}]"#;
        let events = GhCli::parse_activity("gh", json).unwrap();
        let seen: Vec<(&str, &str, &str)> = events
            .iter()
            .map(|event| {
                (
                    event.id.as_str(),
                    event.url.as_str(),
                    event.summary.as_str(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "review:PRR_1",
                    "https://x/pull/12",
                    "review (changes requested) by @bob on PR #12 \"Fix login\""
                ),
                (
                    "comment:IC_1",
                    "https://x/pull/12#issuecomment-1",
                    "comment by @ann on PR #12 \"Fix login\""
                ),
            ]
        );
        assert_eq!(events[1].fields["body"], "why?");
    }
}
