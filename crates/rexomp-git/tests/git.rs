//! [`GitCli`] against real git in temp dirs.
#![allow(clippy::unwrap_used, reason = "fixture helpers outside #[test] fns")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use rexomp_domain::ports::{FetchOutcome, Git, PortError, WorktreeStart};
use rexomp_exec::{Cmd, ExecError, Output, Runner, System};
use rexomp_git::{GitCli, GitDeadlines};
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&status.stderr)
    );
}

fn commit(dir: &Path, file: &str) {
    fs::write(dir.join(file), file).unwrap();
    git(dir, &["add", file]);
    git(dir, &["commit", "-q", "-m", file]);
}

/// `origin` (bare, default branch main) and a clone of it at `repo`.
fn setup() -> (TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let seed = root.join("seed");
    fs::create_dir(&seed).unwrap();
    git(&seed, &["init", "-q", "-b", "main"]);
    commit(&seed, "a");
    git(&root, &["clone", "-q", "--bare", "seed", "origin.git"]);
    git(&root, &["clone", "-q", "origin.git", "repo"]);
    (tmp, root.join("repo"))
}

struct Isolated;

impl Runner for Isolated {
    fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
        let cmd = cmd
            .clone()
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        System.run(&cmd)
    }
}

fn cli() -> GitCli {
    GitCli::with_runner(Arc::new(Isolated), GitDeadlines::default())
}

#[test]
fn worktrees_branches_status_and_removal() {
    let (_tmp, repo) = setup();
    let git_port = cli();
    let wt = repo.parent().unwrap().join("repo-feat");

    assert!(git_port.branch_name_valid(&repo, "feat/x").unwrap());
    assert!(!git_port.branch_name_valid(&repo, "bad..name").unwrap());
    git_port
        .worktree_add(
            &repo,
            &wt,
            "feat/x",
            &WorktreeStart::New {
                base: "origin/main".to_owned(),
            },
        )
        .unwrap();
    let worktrees = git_port.worktrees(&repo).unwrap();
    assert_eq!(worktrees.len(), 2);
    assert_eq!(worktrees[0].path, repo);
    assert_eq!(worktrees[1].branch.as_deref(), Some("feat/x"));
    assert!(git_port.branch_exists(&repo, "feat/x").unwrap());
    // `--no-track`: a fresh branch has no upstream.
    assert_eq!(git_port.status(&wt).unwrap().upstream, None);

    fs::write(wt.join("new file.txt"), "x").unwrap();
    let status = git_port.status(&wt).unwrap();
    assert_eq!(status.branch.as_deref(), Some("feat/x"));
    assert_eq!(status.untracked, ["new file.txt"]);
    // The wrap moves the worktree away; prune then forgets it and frees the branch.
    fs::rename(&wt, repo.parent().unwrap().join("trash")).unwrap();
    git_port.worktree_prune(&repo).unwrap();
    assert_eq!(git_port.worktrees(&repo).unwrap().len(), 1);
    git_port.branch_delete(&repo, "feat/x").unwrap();
    assert!(!git_port.branch_exists(&repo, "feat/x").unwrap());
}

#[test]
fn unpushed_commits_fetch_and_default_base() {
    let (_tmp, repo) = setup();
    let git_port = cli();
    assert_eq!(git_port.default_base(&repo).unwrap(), "origin/main");
    assert!(git_port.unpushed(&repo, "HEAD", None).unwrap().is_empty());
    commit(&repo, "b");
    let unpushed = git_port.unpushed(&repo, "HEAD", None).unwrap();
    assert_eq!(unpushed.len(), 1);
    assert!(unpushed[0].ends_with(" b"));
    assert_eq!(git_port.fetch(&repo, "main", false), FetchOutcome::Fetched);
    assert_eq!(
        git_port.fetch(&repo, "no-such-branch", false),
        FetchOutcome::Stale
    );
}

#[test]
fn revs_and_fast_forwards_only() {
    let (_tmp, repo) = setup();
    let git_port = cli();
    assert_eq!(git_port.rev(&repo, "no-such-ref").unwrap(), None);
    let other = repo.parent().unwrap().join("other");
    git(
        repo.parent().unwrap(),
        &["clone", "-q", "origin.git", "other"],
    );
    commit(&other, "c");
    git(&other, &["push", "-q", "origin", "main"]);
    assert_eq!(git_port.fetch(&repo, "", true), FetchOutcome::Fetched);
    let before = git_port.rev(&repo, "HEAD").unwrap();
    git_port.fast_forward(&repo, "origin/main").unwrap();
    assert_ne!(git_port.rev(&repo, "HEAD").unwrap(), before);

    commit(&other, "d");
    git(&other, &["push", "-q", "origin", "main"]);
    commit(&repo, "diverged");
    assert_eq!(git_port.fetch(&repo, "", true), FetchOutcome::Fetched);
    assert!(matches!(
        git_port.fast_forward(&repo, "origin/main"),
        Err(PortError::Failed { .. })
    ));
}

#[test]
fn without_a_remote_unpushed_needs_a_base_and_the_base_is_the_local_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = fs::canonicalize(tmp.path()).unwrap();
    git(&repo, &["init", "-q", "-b", "trunk"]);
    commit(&repo, "a");
    let git_port = cli();
    assert_eq!(git_port.default_base(&repo).unwrap(), "trunk");
    assert!(matches!(
        git_port.unpushed(&repo, "HEAD", None),
        Err(PortError::Refused(_))
    ));
    git(&repo, &["checkout", "-q", "-b", "work"]);
    commit(&repo, "b");
    assert_eq!(
        git_port
            .unpushed(&repo, "HEAD", Some("trunk"))
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn config_reads_single_keys_and_patterns() {
    let (_tmp, repo) = setup();
    git(
        &repo,
        &["config", "branch.feat/a.b.rexomp-ticket", "https://t/1"],
    );
    git(
        &repo,
        &["config", "branch.feat/a.b.description", "two\nlines"],
    );
    let git_port = cli();
    assert_eq!(
        git_port
            .config_get(&repo, "branch.feat/a.b.rexomp-ticket")
            .unwrap()
            .as_deref(),
        Some("https://t/1")
    );
    assert_eq!(git_port.config_get(&repo, "branch.none.x").unwrap(), None);
    let found = git_port
        .config_regexp(&repo, r"^branch\..*\.(rexomp-|description$)")
        .unwrap();
    assert_eq!(found.len(), 2);
    assert!(found.contains(&(
        "branch.feat/a.b.description".to_owned(),
        "two\nlines".to_owned()
    )));
    assert!(
        git_port
            .config_regexp(&repo, "^nothing\\.")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn outside_a_repository_is_an_error_not_a_panic() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(matches!(
        cli().status(tmp.path()),
        Err(PortError::Failed { .. })
    ));
}

#[test]
fn worktrees_reuse_a_local_branch_or_track_a_remote_only_one() {
    let (_tmp, repo) = setup();
    let root = repo.parent().unwrap().to_path_buf();
    let git_port = cli();
    // A colleague's branch, only on origin.
    git(&root.join("seed"), &["checkout", "-q", "-b", "colleague"]);
    commit(&root.join("seed"), "b");
    git(
        &root.join("seed"),
        &["push", "-q", "../origin.git", "colleague"],
    );
    assert_eq!(
        git_port.fetch(&repo, "colleague", false),
        FetchOutcome::Fetched
    );
    assert!(
        git_port
            .rev(&repo, "refs/remotes/origin/colleague")
            .unwrap()
            .is_some()
    );
    let tracked = root.join("repo-colleague");
    git_port
        .worktree_add(&repo, &tracked, "colleague", &WorktreeStart::Tracking)
        .unwrap();
    assert_eq!(
        git_port.status(&tracked).unwrap().upstream.as_deref(),
        Some("origin/colleague")
    );
    // A local branch, reused as is.
    git(&repo, &["branch", "mine"]);
    let reused = root.join("repo-mine");
    git_port
        .worktree_add(&repo, &reused, "mine", &WorktreeStart::Existing)
        .unwrap();
    assert_eq!(
        git_port.status(&reused).unwrap().branch.as_deref(),
        Some("mine")
    );
    // A branch checked out elsewhere cannot get a second worktree.
    assert!(
        git_port
            .worktree_add(
                &repo,
                &root.join("repo-mine-2"),
                "mine",
                &WorktreeStart::Existing
            )
            .is_err()
    );
    assert_eq!(
        git_port.fetch(&repo, "nobody-has-this", false),
        FetchOutcome::Stale
    );
}
