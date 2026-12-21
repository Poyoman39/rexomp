use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rexomp_store::paths::Project;
use rexomp_tui::data::SourceData;
use serde_json::{Value, json};

use super::host::DashHost;

/// Commits since the fork with their diffstat, and how far the base moved on.
pub(super) struct Branch {
    log: String,
    stat: String,
    behind: u64,
}

impl DashHost {
    /// `git status --porcelain=v2 --branch` of a worktree, run once for `git.status` and
    /// `rexomp_tab.upstream`.
    fn worktree_status(&self, worktree: &str) -> Result<Arc<str>, String> {
        let stamps = Project::git_dir(Path::new(worktree)).map_or([None, None], |git_dir| {
            ["index", "HEAD"].map(|name| {
                fs::metadata(git_dir.join(name))
                    .and_then(|metadata| metadata.modified())
                    .ok()
            })
        });
        let tag = (stamps, self.status_generation.load(Ordering::Relaxed));
        self.statuses.get(PathBuf::from(worktree), tag, || {
            self.git(
                Path::new(worktree),
                &["status", "--porcelain=v2", "--branch"],
            )
            .map(Arc::from)
        })
    }

    /// A `--porcelain=v2` entry as `(X, Y, path)` with v1's codes: ` ` unchanged, `?` untracked,
    /// and `orig -> path` for a rename.
    pub(super) fn status_entry(line: &str) -> Option<(char, char, String)> {
        let (kind, rest) = line.split_once(' ')?;
        let count = match kind {
            "?" => return Some(('?', '?', rest.to_owned())),
            "1" => 8,
            "2" => 9,
            "u" => 10,
            _ => return None,
        };
        let fields: Vec<&str> = rest.splitn(count, ' ').collect();
        let (Some(code), Some(path), true) = (fields.first(), fields.last(), fields.len() == count)
        else {
            return None;
        };
        let path = match path.split_once('\t') {
            Some((path, orig)) if kind == "2" => format!("{orig} -> {path}"),
            _ => (*path).to_owned(),
        };
        let mut code = code.chars().map(|c| if c == '.' { ' ' } else { c });
        Some((code.next()?, code.next()?, path))
    }

    /// Staged, not staged and untracked files under their headings.
    pub(super) fn git_status(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let out = self.worktree_status(&rexomp_tab.worktree)?;
        let (mut staged, mut unstaged, mut untracked) = (Vec::new(), Vec::new(), Vec::new());
        for (x, y, path) in out.lines().filter_map(Self::status_entry) {
            if x == '?' {
                untracked.push(('?', path));
                continue;
            }
            if x != ' ' {
                staged.push((x, path.clone()));
            }
            if y != ' ' {
                unstaged.push((y, path));
            }
        }
        let mut items = Vec::new();
        for (group, title, files) in [
            ("staged", "Staged", staged),
            ("unstaged", "Not staged", unstaged),
            ("untracked", "Untracked", untracked),
        ] {
            if files.is_empty() {
                continue;
            }
            items.push(json!({"kind": "heading", "text": format!(" {title}")}));
            for (code, path) in files {
                items.push(json!({
                    "kind": group, "text": format!("   {code} {path}"), "path": path,
                    "file": Path::new(&rexomp_tab.worktree).join(&path),
                }));
            }
        }
        Ok(Self::records(items))
    }

    /// Commits since the fork with their diffstat, and how far the base moved on (Rebase).
    /// In place there is no base: only `meta.in_place`, which hides the Done section.
    pub(super) fn git_commits(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        if rexomp_tab.in_place {
            return Ok(Self::meta(json!({"in_place": true})));
        }
        let branch = self.branch(&rexomp_tab.worktree, &rexomp_tab.base)?;
        let ahead = self
            .worktree_status(&rexomp_tab.worktree)
            .ok()
            .and_then(|out| Self::get_ahead(&out))
            .map_or(usize::MAX, |ahead| {
                usize::try_from(ahead).unwrap_or(usize::MAX)
            });
        let items: Vec<Value> = branch
            .log
            .lines()
            .enumerate()
            .map(|(i, line)| {
                let (hash, subject) = line.split_once(' ').unwrap_or((line, ""));
                json!({"hash": hash, "subject": subject, "pushed": i >= ahead})
            })
            .collect();
        let mut data = Self::records(items);
        let count = data.items.len();
        data.meta = json!({
            "count": count, "stat": branch.stat.trim(), "behind": branch.behind, "base": rexomp_tab.base,
        })
        .as_object()
        .cloned()
        .unwrap_or_default();
        Ok(data)
    }

    /// [`Branch`] of a worktree, computed again only when HEAD or the base moved.
    fn branch(&self, worktree: &str, base: &str) -> Result<Arc<Branch>, String> {
        let cwd = Path::new(worktree);
        let heads = self
            .git
            .rev_parse(cwd, &["HEAD", base])
            .map_err(|e| e.to_string())?;
        self.branches
            .get(PathBuf::from(worktree), format!("{base}\n{heads}"), || {
                let log = self
                    .git
                    .log_range(cwd, &format!("{base}..HEAD"))
                    .map_err(|e| e.to_string())?;
                let stat = self
                    .git
                    .shortstat(cwd, &format!("{base}...HEAD"))
                    .unwrap_or_default();
                Ok(Arc::new(Branch {
                    log,
                    stat,
                    behind: self.behind(cwd, base),
                }))
            })
    }

    /// Commits on `base` that HEAD lacks.
    pub(super) fn behind(&self, cwd: &Path, base: &str) -> u64 {
        self.git
            .rev_list_count(cwd, &format!("HEAD..{base}"))
            .unwrap_or(0)
    }

    /// `<branch> → <upstream> ↑a ↓b`, from `git status --branch`; nothing in place.
    pub(super) fn upstream(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        if rexomp_tab.in_place {
            return Ok(SourceData::default());
        }
        let out = self.worktree_status(&rexomp_tab.worktree)?;
        let mut meta =
            json!({"branch": rexomp_tab.branch, "upstream": null, "ahead": 0, "behind": 0});
        for line in out.lines() {
            if let Some(head) = line.strip_prefix("# branch.head ") {
                meta["branch"] = json!(head);
            } else if let Some(upstream) = line.strip_prefix("# branch.upstream ") {
                meta["upstream"] = json!(upstream);
            } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
                let (ahead, behind) = Self::get_ahead_behind(ab);
                meta["ahead"] = json!(ahead);
                meta["behind"] = json!(behind);
            }
        }
        Ok(Self::meta(meta))
    }

    fn get_ahead_behind(ab: &str) -> (u64, u64) {
        let mut parts = ab.split_whitespace();
        let num = |p: Option<&str>| {
            p.and_then(|p| p.get(1..))
                .and_then(|p| p.parse::<u64>().ok())
                .unwrap_or(0)
        };
        (num(parts.next()), num(parts.next()))
    }

    fn get_ahead(status: &str) -> Option<u64> {
        let has_upstream = status
            .lines()
            .any(|line| line.starts_with("# branch.upstream "));
        status
            .lines()
            .filter(|_| has_upstream)
            .find_map(|line| line.strip_prefix("# branch.ab "))
            .map(|ab| Self::get_ahead_behind(ab).0)
    }
}
