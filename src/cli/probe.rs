//! `rexomp debug git|gh|rex …`: read-only calls through the ports, to try the adapters.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Subcommand;
use rexomp_domain::ports::{Gh, Git, Rex};
use rexomp_gh::GhCli;
use rexomp_git::{GitCli, GitDeadlines};
use rexomp_rex::RexCli;
use rexomp_store::paths::Project;

use super::shared::Shared;

#[derive(Subcommand)]
pub enum GitCommand {
    /// Branch, upstream, ahead/behind and changes of a worktree (default: here).
    Status { path: Option<PathBuf> },
    /// Worktrees of this repository.
    Worktrees,
    /// The base new branches start from: origin/HEAD, origin/main, origin/master, else local.
    Base,
    /// Commits of a branch that are on no remote.
    Unpushed { branch: String },
}

#[derive(Subcommand)]
pub enum GhCommand {
    /// The latest pull request whose head is BRANCH, any state.
    Pr { branch: String },
}

#[derive(Subcommand)]
pub enum RexCommand {
    /// This pane's block, window and session (from REX_BLOCK).
    Where,
}

pub struct Probe;

impl Probe {
    pub fn git(command: GitCommand) -> ExitCode {
        let timeouts = Shared::timeouts();
        let git = GitCli::new(GitDeadlines {
            local: timeouts.git,
            worktree: timeouts.git_worktree,
            fetch_interactive: timeouts.fetch_interactive,
            fetch_background: timeouts.fetch_background,
            review_status: timeouts.review_status,
        });
        let Some(root) = Self::root() else {
            return Shared::fail("not inside a git repository");
        };
        let result = match command {
            GitCommand::Status { path } => {
                let path = path.unwrap_or_else(|| PathBuf::from("."));
                git.status(&path).map(|status| {
                    println!(
                        "branch    {}",
                        status.branch.as_deref().unwrap_or("(detached)")
                    );
                    println!("upstream  {}", status.upstream.as_deref().unwrap_or("-"));
                    println!("ahead     {}  behind {}", status.ahead, status.behind);
                    for change in &status.changes {
                        println!("  {}{} {}", change.code[0], change.code[1], change.path);
                    }
                    for path in &status.conflicted {
                        println!("  UU {path}");
                    }
                    for path in &status.untracked {
                        println!("  ?? {path}");
                    }
                    if status.clean() {
                        println!("clean");
                    }
                })
            }
            GitCommand::Worktrees => git.worktrees(&root).map(|worktrees| {
                for worktree in worktrees {
                    let branch = worktree.branch.as_deref().unwrap_or("(detached)");
                    let gone = if worktree.prunable { "  (gone)" } else { "" };
                    println!("{}  {branch}{gone}", worktree.path.display());
                }
            }),
            GitCommand::Base => git.default_base(&root).map(|base| println!("{base}")),
            GitCommand::Unpushed { branch } => {
                let base = git.default_base(&root).ok();
                git.unpushed(&root, &branch, base.as_deref())
                    .map(|commits| {
                        commits.iter().for_each(|commit| println!("{commit}"));
                        println!("{} unpushed", commits.len());
                    })
            }
        };
        result.map_or_else(Shared::fail, |()| ExitCode::SUCCESS)
    }

    pub fn gh(command: GhCommand) -> ExitCode {
        let GhCommand::Pr { branch } = command;
        let Some(root) = Self::root() else {
            return Shared::fail("not inside a git repository");
        };
        let gh = GhCli::new(Shared::timeouts().gh);
        match gh.pr_for_branch(&root, &branch) {
            Ok(Some(pr)) => {
                println!("#{} {:?} {}\n{}", pr.number, pr.state, pr.title, pr.url);
                ExitCode::SUCCESS
            }
            Ok(None) => {
                println!("no pull request for {branch}");
                ExitCode::SUCCESS
            }
            Err(error) => Shared::fail(error),
        }
    }

    pub fn rex(command: RexCommand) -> ExitCode {
        let RexCommand::Where = command;
        let Some(block) = std::env::var("REX_BLOCK").ok().filter(|b| !b.is_empty()) else {
            return Shared::fail("not in a Rex pane: REX_BLOCK is not set");
        };
        let rex = RexCli::new(Shared::timeouts().rex);
        let place = match rex.block_inspect(&block) {
            Ok(place) => place,
            Err(error) => return Shared::fail(error),
        };
        println!("block    {}  {}", place.block.block_id, place.block.label);
        let session = rex.session_inspect(&place.session_id);
        let window = session.as_ref().ok().and_then(|session| {
            session
                .windows
                .iter()
                .find(|window| window.window_id == place.block.window_id)
        });
        let label = window.map_or("", |window| window.label.as_str());
        println!("window   {}  {label}", place.block.window_id);
        match &session {
            Ok(session) => println!(
                "session  {}  {} ({} windows)",
                session.session_id,
                session.label,
                session.windows.len()
            ),
            Err(error) => println!("session  {}  ({error})", place.session_id),
        }
        match rex.apps() {
            Ok(apps) => {
                for app in apps {
                    println!("app      {}  {}", app.client_id, app.label);
                }
            }
            Err(error) => println!("apps     ({error})"),
        }
        ExitCode::SUCCESS
    }

    fn root() -> Option<PathBuf> {
        Project::root(&std::env::current_dir().ok()?)
    }
}
