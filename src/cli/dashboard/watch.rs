use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecursiveMode, Watcher};
use rexomp_exec::{Cmd, Runner, System};
use rexomp_store::paths::Project;

use super::host::Refetch;

const QUIET: Duration = Duration::from_secs(2);
const GAP: Duration = Duration::from_secs(10);
const CHUNK: usize = 128 * 1024;
const SOURCES: [&str; 2] = ["builtin:git.status", "builtin:rexomp_tab.upstream"];

/// Runs the first of a burst at once, then at most one more each `gap` while others come.
pub(super) struct Spacing {
    gap: Duration,
    last: Option<Instant>,
    due: Option<Instant>,
}

impl Spacing {
    pub(super) fn new(gap: Duration) -> Spacing {
        Spacing {
            gap,
            last: None,
            due: None,
        }
    }

    pub(super) fn ask(&mut self, now: Instant) {
        self.due
            .get_or_insert(self.last.map_or(now, |last| now.max(last + self.gap)));
    }

    /// Whether to run now.
    pub(super) fn take(&mut self, now: Instant) -> bool {
        let ready = self.due.is_some_and(|due| due <= now);
        if ready {
            (self.last, self.due) = (Some(now), None);
        }
        ready
    }

    /// How long nothing is due.
    pub(super) fn wait(&self, now: Instant) -> Option<Duration> {
        self.due.map(|due| due.saturating_duration_since(now))
    }
}

pub(super) struct Roots {
    worktree: PathBuf,
    git_dir: PathBuf,
    common: PathBuf,
    refs: PathBuf,
}

#[derive(Debug, PartialEq)]
pub(super) enum Change {
    Git,
    Candidate(PathBuf),
    Ignored,
}

#[derive(Default)]
struct Batch {
    refresh: bool,
    candidates: BTreeSet<PathBuf>,
}

impl Roots {
    fn of(worktree: &Path) -> Option<Roots> {
        let worktree = fs::canonicalize(worktree).ok()?;
        let git_dir = fs::canonicalize(Project::git_dir(&worktree)?).ok()?;
        let common = fs::read_to_string(git_dir.join("commondir"))
            .ok()
            .and_then(|relative| fs::canonicalize(git_dir.join(relative.trim())).ok())
            .unwrap_or_else(|| git_dir.clone());
        Some(Roots::new(worktree, git_dir, common))
    }

    pub(super) fn new(worktree: PathBuf, git_dir: PathBuf, common: PathBuf) -> Roots {
        Roots {
            refs: common.join("refs"),
            worktree,
            git_dir,
            common,
        }
    }

    pub(super) fn classify(&self, path: &Path) -> Change {
        if path.starts_with(&self.git_dir) || path.starts_with(&self.common) {
            let (parent, name) = (path.parent(), path.file_name());
            let in_git_dir = parent == Some(self.git_dir.as_path())
                && (name == Some("HEAD".as_ref()) || name == Some("index".as_ref()));
            let packed =
                parent == Some(self.common.as_path()) && name == Some("packed-refs".as_ref());
            return if in_git_dir || packed || path.starts_with(&self.refs) {
                Change::Git
            } else {
                Change::Ignored
            };
        }
        match path.strip_prefix(&self.worktree) {
            Ok(relative) if !relative.as_os_str().is_empty() => {
                Change::Candidate(relative.to_owned())
            }
            _ => Change::Ignored,
        }
    }

    pub(super) fn watch(
        worktree: &Path,
        git_deadline: Duration,
        generation: Arc<AtomicU64>,
        refetch: Refetch,
    ) -> notify::Result<()> {
        let roots = Roots::of(worktree)
            .ok_or_else(|| notify::Error::generic("no git dir for the worktree"))?;
        let (sender, events) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |event| {
            let _ = sender.send(event);
        })?;
        watcher.watch(&roots.worktree, RecursiveMode::Recursive)?;
        if !roots.git_dir.starts_with(&roots.worktree) {
            watcher.watch(&roots.git_dir, RecursiveMode::NonRecursive)?;
        }
        if !roots.common.starts_with(&roots.worktree) {
            watcher.watch(&roots.refs, RecursiveMode::Recursive)?;
            watcher.watch(&roots.common, RecursiveMode::NonRecursive)?;
        }
        std::thread::spawn(move || {
            let _watcher = watcher;
            roots.follow(&events, git_deadline, &generation, &refetch);
        });
        Ok(())
    }

    fn follow(
        &self,
        events: &Receiver<notify::Result<Event>>,
        git_deadline: Duration,
        generation: &AtomicU64,
        refetch: &Refetch,
    ) {
        let mut last: Option<Instant> = None;
        while let Ok(first) = events.recv() {
            let mut batch = Batch::default();
            self.add(&mut batch, first);
            let mut quiet = Instant::now() + QUIET;
            loop {
                let ready = last.map_or(quiet, |at| quiet.max(at + GAP));
                let left = ready.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                match events.recv_timeout(left) {
                    Ok(event) => {
                        self.add(&mut batch, event);
                        quiet = Instant::now() + QUIET;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            if batch.refresh || self.any_counted(&batch.candidates, git_deadline) {
                generation.fetch_add(1, Ordering::Relaxed);
                if let Some(refetch) = refetch.get() {
                    SOURCES.iter().for_each(|id| refetch((*id).to_owned()));
                }
                last = Some(Instant::now());
            }
        }
    }

    fn add(&self, batch: &mut Batch, event: notify::Result<Event>) {
        match event {
            Ok(event) if event.need_rescan() => batch.refresh = true,
            Ok(Event {
                kind: EventKind::Access(_),
                ..
            }) => {}
            Ok(event) => event
                .paths
                .iter()
                .for_each(|path| match self.classify(path) {
                    Change::Git => batch.refresh = true,
                    Change::Candidate(relative) => {
                        batch.candidates.insert(relative);
                    }
                    Change::Ignored => {}
                }),
            Err(_) => batch.refresh = true,
        }
    }

    fn any_counted(&self, candidates: &BTreeSet<PathBuf>, git_deadline: Duration) -> bool {
        let mut chunks: Vec<(usize, Vec<&Path>)> = Vec::new();
        candidates.iter().for_each(|path| {
            let len = path.as_os_str().len() + 1;
            match chunks.last_mut() {
                Some((size, paths)) if *size + len <= CHUNK => {
                    *size += len;
                    paths.push(path);
                }
                _ => chunks.push((len, vec![path])),
            }
        });
        chunks.iter().any(|(_, paths)| {
            let cmd = Cmd::git(git_deadline)
                .cwd(&self.worktree)
                .args(["check-ignore", "-z", "--"])
                .args(paths);
            System.run(&cmd).map_or(true, |out| {
                !out.success()
                    || out.stdout.split('\0').filter(|p| !p.is_empty()).count() != paths.len()
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{Change, Roots};

    fn linked() -> Roots {
        Roots::new(
            PathBuf::from("/w/tab"),
            PathBuf::from("/repo/.git/worktrees/tab"),
            PathBuf::from("/repo/.git"),
        )
    }

    #[test]
    fn git_dir_files_count_only_for_head_index_and_refs() {
        let roots = linked();
        [
            "/repo/.git/worktrees/tab/HEAD",
            "/repo/.git/worktrees/tab/index",
            "/repo/.git/packed-refs",
            "/repo/.git/refs/heads/main",
            "/repo/.git/refs/remotes/origin/tab",
        ]
        .into_iter()
        .for_each(|path| assert_eq!(roots.classify(Path::new(path)), Change::Git, "{path}"));
        [
            "/repo/.git/worktrees/tab/index.lock",
            "/repo/.git/worktrees/tab/logs/HEAD",
            "/repo/.git/worktrees/other/HEAD",
            "/repo/.git/objects/ab/cdef",
            "/repo/.git/HEAD",
            "/elsewhere/file",
        ]
        .into_iter()
        .for_each(|path| assert_eq!(roots.classify(Path::new(path)), Change::Ignored, "{path}"));
    }

    #[test]
    fn worktree_paths_are_candidates_and_its_git_dir_is_not() {
        let main = Roots::new(
            PathBuf::from("/repo"),
            PathBuf::from("/repo/.git"),
            PathBuf::from("/repo/.git"),
        );
        assert_eq!(
            main.classify(Path::new("/repo/src/main.rs")),
            Change::Candidate(PathBuf::from("src/main.rs"))
        );
        assert_eq!(main.classify(Path::new("/repo/.git/HEAD")), Change::Git);
        assert_eq!(
            main.classify(Path::new("/repo/.git/objects/ab/cdef")),
            Change::Ignored
        );
        assert_eq!(main.classify(Path::new("/repo")), Change::Ignored);
    }
}
