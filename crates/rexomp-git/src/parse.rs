//! Parsers of git's machine-readable outputs. Pure, so they are tested on fixtures.

use std::path::PathBuf;

use rexomp_domain::ports::{Change, Status, WorktreeEntry};

pub struct Parse;

impl Parse {
    /// `git worktree list --porcelain -z`: attributes separated by NUL, entries by an empty one.
    pub fn worktrees(output: &str) -> Vec<WorktreeEntry> {
        let mut entries = Vec::new();
        let mut current: Option<WorktreeEntry> = None;
        for field in output.split('\0') {
            if field.is_empty() {
                entries.extend(current.take());
                continue;
            }
            let (key, value) = field.split_once(' ').unwrap_or((field, ""));
            if key == "worktree" {
                entries.extend(current.take());
                current = Some(WorktreeEntry {
                    path: PathBuf::from(value),
                    branch: None,
                    head: None,
                    bare: false,
                    prunable: false,
                });
                continue;
            }
            let Some(entry) = current.as_mut() else {
                continue;
            };
            match key {
                "HEAD" => entry.head = Some(value.to_owned()),
                "branch" => {
                    entry.branch = Some(
                        value
                            .strip_prefix("refs/heads/")
                            .unwrap_or(value)
                            .to_owned(),
                    )
                }
                "bare" => entry.bare = true,
                "prunable" => entry.prunable = true,
                _ => {}
            }
        }
        entries.extend(current);
        entries
    }

    /// `git status --porcelain=v2 --branch -z`.
    pub fn status(output: &str) -> Status {
        let mut status = Status::default();
        let mut fields = output.split('\0').filter(|field| !field.is_empty());
        while let Some(field) = fields.next() {
            if let Some(header) = field.strip_prefix("# ") {
                Self::header(header, &mut status);
                continue;
            }
            let (kind, rest) = field.split_once(' ').unwrap_or((field, ""));
            match kind {
                "1" | "2" | "u" => {
                    // Fields between `XY` and the path, which may itself hold spaces.
                    let between = match kind {
                        "1" => 6,
                        "2" => 7,
                        _ => 8,
                    };
                    let mut parts = rest.splitn(between + 2, ' ');
                    let xy: Vec<char> = parts.next().unwrap_or("").chars().collect();
                    let Some(path) = parts.nth(between).map(str::to_owned) else {
                        continue;
                    };
                    if kind == "2" {
                        // A rename carries its original path as the next field.
                        fields.next();
                    }
                    if kind == "u" {
                        status.conflicted.push(path);
                    } else {
                        status.changes.push(Change {
                            code: [
                                xy.first().copied().unwrap_or('.'),
                                xy.get(1).copied().unwrap_or('.'),
                            ],
                            path,
                        });
                    }
                }
                "?" => status.untracked.push(rest.to_owned()),
                _ => {}
            }
        }
        status
    }

    fn header(header: &str, status: &mut Status) {
        let (key, value) = header.split_once(' ').unwrap_or((header, ""));
        match key {
            "branch.head" if value != "(detached)" => status.branch = Some(value.to_owned()),
            "branch.upstream" => status.upstream = Some(value.to_owned()),
            "branch.ab" => {
                let mut counts = value.split(' ');
                let mut count = |sign: char| {
                    counts
                        .next()
                        .and_then(|count| count.strip_prefix(sign))
                        .and_then(|count| count.parse().ok())
                        .unwrap_or(0)
                };
                status.ahead = count('+');
                status.behind = count('-');
            }
            _ => {}
        }
    }

    /// `git config -z --get-regexp`: entries end with NUL, key and value split by a newline.
    pub fn config(output: &str) -> Vec<(String, String)> {
        output
            .split('\0')
            .filter(|entry| !entry.is_empty())
            .map(|entry| match entry.split_once('\n') {
                Some((key, value)) => (key.to_owned(), value.to_owned()),
                None => (entry.to_owned(), String::new()),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use rexomp_domain::ports::Change;

    use super::Parse;

    #[test]
    fn worktrees_with_detached_bare_and_prunable_entries() {
        let output = "worktree /repo\0HEAD aaa\0branch refs/heads/main\0\0\
                      worktree /repo-x y\0HEAD bbb\0detached\0\0\
                      worktree /gone\0HEAD ccc\0branch refs/heads/feat/a.b\0prunable gitdir file points to non-existent location\0\0";
        let entries = Parse::worktrees(output);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].branch.as_deref(), Some("main"));
        assert_eq!(entries[1].path, PathBuf::from("/repo-x y"));
        assert_eq!(entries[1].branch, None);
        assert_eq!(entries[2].branch.as_deref(), Some("feat/a.b"));
        assert!(entries[2].prunable && !entries[0].prunable);
    }

    #[test]
    fn status_reads_headers_changes_renames_conflicts_and_untracked() {
        let output = "# branch.oid abc\0# branch.head feat/x\0# branch.upstream origin/feat/x\0\
                      # branch.ab +2 -1\0\
                      1 .M N... 100644 100644 100644 h1 h2 src/a file.rs\0\
                      2 R. N... 100644 100644 100644 h1 h2 R100 new.rs\0old.rs\0\
                      u UU N... 100644 100644 100644 100644 h1 h2 h3 both.rs\0\
                      ? notes.md\0";
        let status = Parse::status(output);
        assert_eq!(status.branch.as_deref(), Some("feat/x"));
        assert_eq!(status.upstream.as_deref(), Some("origin/feat/x"));
        assert_eq!((status.ahead, status.behind), (2, 1));
        assert_eq!(
            status.changes,
            [
                Change {
                    code: ['.', 'M'],
                    path: "src/a file.rs".to_owned()
                },
                Change {
                    code: ['R', '.'],
                    path: "new.rs".to_owned()
                },
            ]
        );
        assert_eq!(status.conflicted, ["both.rs"]);
        assert_eq!(status.untracked, ["notes.md"]);
        assert!(!status.clean());

        let detached = Parse::status("# branch.oid abc\0# branch.head (detached)\0");
        assert_eq!(detached.branch, None);
        assert!(detached.clean());
    }

    #[test]
    fn config_values_may_hold_spaces_and_newlines() {
        let output =
            "branch.feat/a.b.description\nline one\nline two\0branch.x.rexomp-tab\nwindow:1\0";
        assert_eq!(
            Parse::config(output),
            [
                (
                    "branch.feat/a.b.description".to_owned(),
                    "line one\nline two".to_owned()
                ),
                ("branch.x.rexomp-tab".to_owned(), "window:1".to_owned()),
            ]
        );
    }
}
