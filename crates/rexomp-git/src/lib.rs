//! git port of rexomp (architecture §7, §8, §12.1): the domain's [`Git`] over the git CLI,
//! every call under a deadline.

pub mod parse;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use rexomp_domain::ports::{
    FetchOutcome, Git, PortError, PortResult, Status, WorktreeEntry, WorktreeStart,
};
use rexomp_exec::{Cmd, ExecError, Output, Runner, System};

use crate::parse::Parse;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GitDeadlines {
    pub local: Duration,
    pub worktree: Duration,
    pub fetch_interactive: Duration,
    pub fetch_background: Duration,
    pub git_status: Duration,
}

impl Default for GitDeadlines {
    /// §12.1.
    fn default() -> GitDeadlines {
        GitDeadlines {
            local: Duration::from_secs(5),
            worktree: Duration::from_secs(60),
            fetch_interactive: Duration::from_secs(3),
            fetch_background: Duration::from_secs(30),
            git_status: Duration::from_secs(30),
        }
    }
}

#[derive(Clone)]
pub struct GitCli {
    runner: Arc<dyn Runner>,
    deadlines: GitDeadlines,
}

impl GitCli {
    pub fn new(deadlines: GitDeadlines) -> GitCli {
        GitCli::with_runner(Arc::new(System), deadlines)
    }

    pub fn with_runner(runner: Arc<dyn Runner>, deadlines: GitDeadlines) -> GitCli {
        GitCli { runner, deadlines }
    }

    fn cmd(repo: &Path, deadline: Duration) -> Cmd {
        Cmd::git(deadline).arg("-C").arg(repo)
    }

    fn local<I, S>(&self, repo: &Path, args: I) -> Cmd
    where
        I: IntoIterator<Item = S>,
        S: AsRef<std::ffi::OsStr>,
    {
        Self::cmd(repo, self.deadlines.local).args(args)
    }

    pub fn git_status(&self, worktree: &Path) -> PortResult<Status> {
        self.status_within(worktree, self.deadlines.git_status)
    }

    fn status_within(&self, worktree: &Path, deadline: Duration) -> PortResult<Status> {
        let cmd = Self::cmd(worktree, deadline).args([
            "status",
            "--porcelain=v2",
            "--branch",
            "-z",
            "--untracked-files=all",
        ]);
        Ok(Parse::status(&self.ok(&cmd)?))
    }

    pub fn merge_base(&self, repo: &Path, rev: &str, other: &str) -> PortResult<String> {
        let cmd = self.local(repo, ["merge-base", rev, other]);
        Ok(self.ok(&cmd)?.trim().to_owned())
    }

    pub fn rev_parse(&self, repo: &Path, revs: &[&str]) -> PortResult<String> {
        self.ok(&self.local(repo, ["rev-parse"]).args(revs))
    }

    pub fn log_range(&self, repo: &Path, range: &str) -> PortResult<String> {
        self.ok(&self.local(repo, ["log", "--oneline", range]))
    }

    pub fn shortstat(&self, repo: &Path, rev: &str) -> PortResult<String> {
        self.ok(&self.local(repo, Self::DIFF).args(["--shortstat", rev]))
    }

    pub fn rev_list_count(&self, repo: &Path, range: &str) -> PortResult<u64> {
        let cmd = self.local(repo, ["rev-list", "--count", range]);
        self.ok(&cmd)?
            .trim()
            .parse()
            .map_err(|error: std::num::ParseIntError| PortError::Parse {
                cmd: cmd.to_string(),
                reason: error.to_string(),
            })
    }

    pub fn diff(&self, repo: &Path, rev: &str) -> PortResult<String> {
        self.ok(&self.local(repo, Self::DIFF).arg(rev))
    }

    pub fn diff_names(&self, repo: &Path, rev: &str) -> PortResult<String> {
        self.ok(&self.local(repo, Self::DIFF).args(["--name-status", rev]))
    }

    pub fn diff_new_file(&self, repo: &Path, path: &str) -> PortResult<String> {
        let cmd = self
            .local(repo, Self::DIFF)
            .args(["--no-index", "--", "/dev/null", path]);
        let output = self.output(&cmd)?;
        match output.code {
            0 | 1 => Ok(output.stdout),
            code => Err(PortError::Failed {
                cmd: cmd.to_string(),
                code,
                stderr: output.stderr.trim().to_owned(),
            }),
        }
    }

    pub fn show_to(&self, repo: &Path, rev: &str, path: &str, file: &Path) -> PortResult<()> {
        let cmd = self
            .local(repo, ["show"])
            .arg(format!("{rev}:{path}"))
            .stdout_to(file);
        self.ok(&cmd).map(drop)
    }

    const DIFF: [&str; 5] = [
        "-c",
        "core.quotePath=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
    ];

    /// Runs `cmd`; any exit code is returned, only a failure to run is an error.
    fn output(&self, cmd: &Cmd) -> PortResult<Output> {
        self.runner.run(cmd).map_err(|error| match error {
            ExecError::Timeout { cmd, after } => PortError::Timeout {
                cmd,
                after_ms: u64::try_from(after.as_millis()).unwrap_or(u64::MAX),
            },
            ExecError::Spawn { cmd, source } => PortError::Unavailable {
                cmd,
                reason: source.to_string(),
            },
        })
    }

    /// Runs `cmd` and requires exit 0.
    fn ok(&self, cmd: &Cmd) -> PortResult<String> {
        let output = self.output(cmd)?;
        if output.success() {
            return Ok(output.stdout);
        }
        Err(PortError::Failed {
            cmd: cmd.to_string(),
            code: output.code,
            stderr: output.stderr.trim().to_owned(),
        })
    }

    /// Exit 0 → `Some`, exit 1 → `None` (git's "not found"), anything else is an error.
    fn maybe(&self, cmd: &Cmd) -> PortResult<Option<String>> {
        let output = self.output(cmd)?;
        match output.code {
            0 => Ok(Some(output.stdout)),
            1 => Ok(None),
            code => Err(PortError::Failed {
                cmd: cmd.to_string(),
                code,
                stderr: output.stderr.trim().to_owned(),
            }),
        }
    }

    fn has_ref(&self, repo: &Path, name: &str) -> PortResult<bool> {
        let cmd = self.local(repo, ["rev-parse", "--verify", "--quiet", name]);
        Ok(self.maybe(&cmd)?.is_some())
    }

    fn has_remote(&self, repo: &Path) -> PortResult<bool> {
        Ok(!self.ok(&self.local(repo, ["remote"]))?.trim().is_empty())
    }
}

impl Git for GitCli {
    fn worktrees(&self, repo: &Path) -> PortResult<Vec<WorktreeEntry>> {
        let cmd = self.local(repo, ["worktree", "list", "--porcelain", "-z"]);
        Ok(Parse::worktrees(&self.ok(&cmd)?))
    }

    fn worktree_add(
        &self,
        repo: &Path,
        path: &Path,
        branch: &str,
        start: &WorktreeStart,
    ) -> PortResult<()> {
        let cmd = Self::cmd(repo, self.deadlines.worktree).args(["worktree", "add", "--quiet"]);
        let cmd = match start {
            WorktreeStart::New { base } => {
                cmd.args(["--no-track", "-b", branch]).arg(path).arg(base)
            }
            WorktreeStart::Existing => cmd.arg(path).arg(branch),
            WorktreeStart::Tracking => cmd
                .args(["--track", "-b", branch])
                .arg(path)
                .arg(format!("origin/{branch}")),
        };
        self.ok(&cmd).map(drop)
    }

    fn worktree_add_detached(&self, repo: &Path, path: &Path, rev: &str) -> PortResult<()> {
        let cmd = Self::cmd(repo, self.deadlines.worktree)
            .args(["worktree", "add", "--quiet", "--detach"])
            .arg(path)
            .arg(rev);
        self.ok(&cmd).map(drop)
    }

    fn worktree_move(&self, repo: &Path, from: &Path, to: &Path) -> PortResult<()> {
        let cmd = Self::cmd(repo, self.deadlines.worktree)
            .args(["worktree", "move"])
            .arg(from)
            .arg(to);
        self.ok(&cmd).map(drop)
    }

    fn switch_new(&self, worktree: &Path, branch: &str, base: &str) -> PortResult<()> {
        let cmd = Self::cmd(worktree, self.deadlines.worktree).args([
            "switch",
            "--quiet",
            "--no-track",
            "-c",
            branch,
            base,
        ]);
        self.ok(&cmd).map(drop)
    }

    fn worktree_prune(&self, repo: &Path) -> PortResult<()> {
        self.ok(&self.local(repo, ["worktree", "prune"])).map(drop)
    }

    fn branch_exists(&self, repo: &Path, branch: &str) -> PortResult<bool> {
        self.has_ref(repo, &format!("refs/heads/{branch}"))
    }

    fn branch_delete(&self, repo: &Path, branch: &str) -> PortResult<()> {
        self.ok(&self.local(repo, ["branch", "-D", branch]))
            .map(drop)
    }

    fn branch_name_valid(&self, repo: &Path, branch: &str) -> PortResult<bool> {
        let cmd = self.local(repo, ["check-ref-format", "--branch", branch]);
        Ok(self.output(&cmd)?.success())
    }

    fn status(&self, worktree: &Path) -> PortResult<Status> {
        self.status_within(worktree, self.deadlines.local)
    }

    fn unpushed(&self, repo: &Path, rev: &str, base: Option<&str>) -> PortResult<Vec<String>> {
        let range = if self.has_remote(repo)? {
            vec![rev.to_owned(), "--not".to_owned(), "--remotes".to_owned()]
        } else {
            let base = base.ok_or_else(|| {
                PortError::Refused("no remote and no base to compare with".to_owned())
            })?;
            vec![format!("{base}..{rev}")]
        };
        let cmd = self
            .local(repo, ["log", "--oneline", "--no-decorate"])
            .args(range);
        Ok(self.ok(&cmd)?.lines().map(str::to_owned).collect())
    }

    fn fetch(&self, repo: &Path, refspec: &str, background: bool) -> FetchOutcome {
        let deadline = if background {
            self.deadlines.fetch_background
        } else {
            self.deadlines.fetch_interactive
        };
        let mut cmd = Self::cmd(repo, deadline).args(["fetch", "--quiet", "origin"]);
        if !refspec.is_empty() {
            cmd = cmd.arg(refspec);
        }
        match self.ok(&cmd) {
            Ok(_) => FetchOutcome::Fetched,
            Err(_) => FetchOutcome::Stale,
        }
    }

    fn rev(&self, repo: &Path, rev: &str) -> PortResult<Option<String>> {
        let cmd = self
            .local(repo, ["rev-parse", "--verify", "--quiet"])
            .arg(format!("{rev}^{{commit}}"));
        Ok(self.maybe(&cmd)?.map(|sha| sha.trim().to_owned()))
    }

    fn fast_forward(&self, repo: &Path, rev: &str) -> PortResult<()> {
        let cmd = self.local(repo, ["merge", "--ff-only", "--quiet", rev]);
        self.ok(&cmd).map(drop)
    }

    fn default_base(&self, repo: &Path) -> PortResult<String> {
        let head = self.local(repo, ["rev-parse", "--abbrev-ref", "origin/HEAD"]);
        if let Some(name) = self.maybe(&head).ok().flatten() {
            let name = name.trim();
            if !name.is_empty() && name != "origin/HEAD" {
                return Ok(name.to_owned());
            }
        }
        for candidate in ["origin/main", "origin/master"] {
            if self.has_ref(repo, &format!("refs/remotes/{candidate}"))? {
                return Ok(candidate.to_owned());
            }
        }
        self.worktrees(repo)?
            .into_iter()
            .next()
            .and_then(|main| main.branch)
            .ok_or_else(|| {
                PortError::Refused("no default branch: the main checkout is detached".to_owned())
            })
    }

    fn config_regexp(&self, repo: &Path, pattern: &str) -> PortResult<Vec<(String, String)>> {
        let cmd = self.local(repo, ["config", "-z", "--get-regexp", pattern]);
        Ok(self
            .maybe(&cmd)?
            .map(|output| Parse::config(&output))
            .unwrap_or_default())
    }
}
