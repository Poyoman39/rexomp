use crate::Result;
use crate::process::run;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const TICKET: &str = "rexomp-ticket";
pub const PREPARED: &str = "rexomp-prepared";
pub const DESCRIPTION: &str = "description";
pub const TAB: &str = "rexomp-tab";
pub const PORT: &str = "rexomp-port";

#[derive(Clone, Serialize, Deserialize)]
pub struct Worktree {
    pub path: String,
    pub branch: Option<String>,
}

pub fn worktrees() -> Result<Vec<Worktree>> {
    Ok(run("git", &["worktree", "list", "--porcelain"])?
        .split("\n\n")
        .filter_map(|entry| {
            Some(Worktree {
                path: entry
                    .lines()
                    .find_map(|line| line.strip_prefix("worktree "))?
                    .to_owned(),
                branch: entry
                    .lines()
                    .find_map(|line| line.strip_prefix("branch refs/heads/"))
                    .map(str::to_owned),
            })
        })
        .collect())
}

pub fn root() -> Result<PathBuf> {
    Ok(PathBuf::from(
        worktrees()?
            .into_iter()
            .next()
            .ok_or("no git worktree found")?
            .path,
    ))
}

pub fn project_name(root: &Path) -> String {
    root.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub fn add_worktree(path: &str, branch: &str) -> Result<()> {
    run("git", &["worktree", "add", "-b", branch, path]).map(drop)
}

pub fn add_existing_worktree(path: &str, branch: &str) -> Result<()> {
    run("git", &["fetch", "origin", branch])?;
    run("git", &["worktree", "add", path, branch]).map(drop)
}

pub fn branch_exists(branch: &str) -> bool {
    run(
        "git",
        &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
    )
    .is_ok()
        || run("git", &["ls-remote", "--heads", "origin", branch])
            .is_ok_and(|output| !output.trim().is_empty())
}

pub fn uncommitted(path: &str) -> Result<usize> {
    Ok(run("git", &["-C", path, "status", "--porcelain"])?
        .lines()
        .count())
}

pub fn unpushed(path: &str) -> Option<usize> {
    run("git", &["-C", path, "log", "--oneline", "@{u}.."])
        .ok()
        .map(|log| log.lines().count())
}

pub fn diffstat(path: &str, main: &str) -> Option<String> {
    let base = run("git", &["-C", path, "merge-base", "HEAD", main]).ok()?;
    let stat = run("git", &["-C", path, "diff", "--shortstat", base.trim()]).ok()?;
    let parts: Vec<(&str, &str)> = stat
        .trim()
        .split(", ")
        .filter_map(|part| part.split_once(' '))
        .collect();
    let (files, unit) = parts.first()?;
    let count = |kind: &str| {
        parts
            .iter()
            .find(|(_, label)| label.starts_with(kind))
            .map_or("0", |(number, _)| *number)
    };
    Some(format!(
        "{files} {} +{} -{}",
        unit.split(' ').next()?,
        count("insertion"),
        count("deletion")
    ))
}

fn count(path: &str, range: &str) -> Option<usize> {
    run("git", &["-C", path, "rev-list", "--count", range])
        .ok()?
        .trim()
        .parse()
        .ok()
}

pub fn behind(path: &str, main: &str) -> Option<usize> {
    count(path, &format!("HEAD..{main}"))
}

pub fn ahead(path: &str, main: &str) -> Option<usize> {
    count(path, &format!("{main}..HEAD"))
}

pub fn remove_worktree(root: &Path, path: &str, force: bool) -> Result<()> {
    let root = root.to_string_lossy();
    let flags: &[&str] = if force { &["--force"] } else { &[] };
    run(
        "git",
        &[&["-C", &root, "worktree", "remove"], flags, &[path]].concat(),
    )
    .map(drop)
}

pub fn delete_branch(root: &Path, branch: &str) -> Result<()> {
    run(
        "git",
        &["-C", &root.to_string_lossy(), "branch", "-D", branch],
    )
    .map(drop)
}

pub fn branch_config(branch: &str, key: &str) -> Option<String> {
    run(
        "git",
        &["config", "--get", &format!("branch.{branch}.{key}")],
    )
    .ok()
    .map(|value| value.trim().to_owned())
    .filter(|value| !value.is_empty())
}

pub fn set_branch_config(branch: &str, key: &str, value: &str) -> Result<()> {
    run("git", &["config", &format!("branch.{branch}.{key}"), value]).map(drop)
}

pub fn unset_branch_config(branch: &str, key: &str) -> Result<()> {
    run(
        "git",
        &["config", "--unset", &format!("branch.{branch}.{key}")],
    )
    .map(drop)
}

fn read_branch_configs(pattern: &str) -> Vec<(String, String, String)> {
    run("git", &["config", "--get-regexp", pattern])
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(' ')?;
            let (branch, key) = name.strip_prefix("branch.")?.rsplit_once('.')?;
            Some((branch.to_owned(), key.to_owned(), value.to_owned()))
        })
        .collect()
}

pub fn get_branch_configs(key: &str) -> Vec<(String, String)> {
    read_branch_configs(&format!(r"^branch\..*\.{key}$"))
        .into_iter()
        .map(|(branch, _, value)| (branch, value))
        .collect()
}

pub fn get_all_branch_configs() -> HashMap<String, HashMap<String, String>> {
    read_branch_configs(r"^branch\.")
        .into_iter()
        .map(|(branch, key, value)| (branch, key, value.trim().to_owned()))
        .filter(|(_, _, value)| !value.is_empty())
        .fold(HashMap::new(), |mut configs, (branch, key, value)| {
            configs
                .entry(branch)
                .or_insert_with(HashMap::new)
                .insert(key, value);
            configs
        })
}

pub fn get_ticket_branches() -> Vec<(String, String)> {
    get_branch_configs(TICKET)
        .into_iter()
        .map(|(branch, url)| (url, branch))
        .collect()
}

pub fn get_github_repo() -> Option<String> {
    let url = run("git", &["remote", "get-url", "origin"]).ok()?;
    let (_, path) = url.trim().split_once("github.com")?;
    let path = path.trim_start_matches([':', '/']);
    let repo = path.strip_suffix(".git").unwrap_or(path);
    (repo.split('/').count() == 2).then(|| repo.to_owned())
}

pub struct Change {
    pub code: char,
    pub path: String,
}

pub struct Status {
    pub branch: String,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
    pub staged: Vec<Change>,
    pub unstaged: Vec<Change>,
    pub untracked: Vec<String>,
}

fn entry(line: &str) -> Option<(char, char, String)> {
    let (kind, rest) = line.split_once(' ')?;
    let count = match kind {
        "1" => 8,
        "2" => 9,
        "u" => 10,
        _ => return None,
    };
    let parts: Vec<&str> = rest.splitn(count, ' ').collect();
    let codes: Vec<char> = parts.first()?.chars().collect();
    let path = parts.get(count - 1)?.split('\t').next()?;
    Some((*codes.first()?, *codes.get(1)?, path.to_owned()))
}

pub fn status() -> Result<Status> {
    let output = run("git", &["status", "--porcelain=v2", "--branch"])?;
    let header = |key: &str| {
        output
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .map(str::to_owned)
    };
    let (ahead, behind) = header("# branch.ab ")
        .and_then(|counts| {
            let (ahead, behind) = counts.split_once(' ')?;
            Some((
                ahead.trim_start_matches('+').parse().ok()?,
                behind.trim_start_matches('-').parse().ok()?,
            ))
        })
        .unwrap_or((0, 0));
    let entries: Vec<(char, char, String)> = output.lines().filter_map(entry).collect();
    let changes = |pick: fn(&(char, char, String)) -> char| {
        entries
            .iter()
            .filter(|entry| pick(entry) != '.')
            .map(|entry| Change {
                code: pick(entry),
                path: entry.2.clone(),
            })
            .collect()
    };
    Ok(Status {
        branch: header("# branch.head ").unwrap_or_else(|| "(unknown)".to_owned()),
        upstream: header("# branch.upstream "),
        ahead,
        behind,
        staged: changes(|entry| entry.0),
        unstaged: changes(|entry| entry.1),
        untracked: output
            .lines()
            .filter_map(|line| line.strip_prefix("? "))
            .map(str::to_owned)
            .collect(),
    })
}

pub fn base() -> Option<String> {
    run("git", &["merge-base", "HEAD", "origin/HEAD"])
        .ok()
        .or_else(|| {
            let main = worktrees().ok()?.into_iter().next()?.branch?;
            run("git", &["merge-base", "HEAD", &main]).ok()
        })
        .map(|base| base.trim().to_owned())
}

pub fn commits_since(base: &str) -> Result<Vec<String>> {
    Ok(run("git", &["log", "--oneline", &format!("{base}..HEAD")])?
        .lines()
        .map(str::to_owned)
        .collect())
}

pub fn shortstat_since(base: &str) -> Result<String> {
    Ok(
        run("git", &["diff", "--shortstat", &format!("{base}..HEAD")])?
            .trim()
            .to_owned(),
    )
}

pub fn toplevel() -> Result<PathBuf> {
    Ok(PathBuf::from(
        run("git", &["rev-parse", "--show-toplevel"])?.trim(),
    ))
}
