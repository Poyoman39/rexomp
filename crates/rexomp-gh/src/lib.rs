//! gh port of rexomp-next (architecture §8.2): the domain's [`Gh`] over the gh CLI, 5 s deadline.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rexomp_domain::ports::{Gh, PortError, PortResult, Pr};
use rexomp_exec::{Cmd, ExecError, Runner, System};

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
        Ok(Cmd::new("gh", self.deadline)
            .cwd(repo)
            .args([
                "pr", "list", "--head", branch, "--state", "all", "--limit", "1",
            ])
            .args(["--json", "number,state,url,title"])
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("NO_COLOR", "1"))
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
        let output = self.runner.run(&cmd).map_err(|error| match error {
            ExecError::Timeout { cmd, after } => PortError::Timeout {
                cmd,
                after_ms: u64::try_from(after.as_millis()).unwrap_or(u64::MAX),
            },
            ExecError::Spawn { cmd, source } => PortError::Unavailable {
                cmd,
                reason: source.to_string(),
            },
        })?;
        if !output.success() {
            return Err(PortError::Failed {
                cmd: cmd.to_string(),
                code: output.code,
                stderr: output.stderr.trim().to_owned(),
            });
        }
        Self::parse(&cmd.to_string(), &output.stdout)
    }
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
}
