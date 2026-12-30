//! Which conversation Codex's TUI shows, between two hooks: `/new` runs none and writes no rollout
//! until the first message, and the thread it left still runs what is queued on it for a minute.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime};

use rexomp_exec::{Cmd, Runner, System};

use super::rollout::Rollout;

const LSOF: Duration = Duration::from_secs(5);
/// A subagent's rollout follows its lock well within this.
const WRITTEN: Duration = Duration::from_millis(500);
const LOCKS: &str = "thread-writer-locks";
const LOCK: &str = ".lock";

/// The threads our Codex holds. It creates `thread-writer-locks/<thread>.lock` when it opens one,
/// also an unused one, and keeps it open.
pub(super) struct Threads {
    /// Codex's home.
    home: PathBuf,
    pid: Option<u32>,
    /// The locks that say nothing of the TUI: another Codex's, a subagent's, a side chat's.
    others: RefCell<HashSet<(String, SystemTime)>>,
    /// When it last opened a conversation that has a rollout. Its lock may go and come back.
    opened: Cell<Option<SystemTime>>,
}

impl Threads {
    /// `rollout` is `<home>/sessions/YYYY/MM/DD/<file>`.
    pub(super) fn beside(rollout: &Path) -> Option<Threads> {
        let sessions = rollout.ancestors().nth(4)?;
        Some(Threads {
            home: sessions.parent()?.to_owned(),
            pid: None,
            others: RefCell::default(),
            opened: Cell::default(),
        })
    }

    pub(super) fn started(&mut self, pid: u32) {
        self.pid = Some(pid);
    }

    pub(super) fn folder(&self) -> PathBuf {
        self.home.join(LOCKS)
    }

    pub(super) fn is_lock(file: &Path) -> bool {
        file.to_string_lossy().ends_with(LOCK)
            && file.parent().is_some_and(|folder| folder.ends_with(LOCKS))
    }

    /// Whether our Codex opened another conversation than `thread` after `since`.
    pub(super) fn has_opened_another(&self, thread: &str, since: SystemTime) -> bool {
        if self.opened.get().is_some_and(|opened| opened > since) {
            return true;
        }
        let new = self.new_locks(thread, since);
        let (Some(newest), Some(pid)) = (new.iter().map(|(_, at)| *at).max(), self.pid) else {
            return false;
        };
        if let Ok(age) = newest.elapsed() {
            thread::sleep(WRITTEN.saturating_sub(age));
        }
        Self::open_files(pid).is_some_and(|open| self.is_conversation_among(new, &open))
    }

    fn new_locks(&self, thread: &str, since: SystemTime) -> Vec<(String, SystemTime)> {
        let others = self.others.borrow();
        self.locks()
            .into_iter()
            .filter(|lock| lock.0 != thread && lock.1 > since && !others.contains(lock))
            .collect()
    }

    /// Whether one of `locks` is a conversation of the Codex that has the files `open`.
    fn is_conversation_among(&self, locks: Vec<(String, SystemTime)>, open: &[PathBuf]) -> bool {
        let named = |thread: &str, end: &str| {
            open.iter().find(|file| {
                file.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.contains(thread) && name.ends_with(end))
            })
        };
        let mut found = false;
        for lock in locks {
            let rollout = named(&lock.0, ".jsonl").and_then(|file| Rollout::read(file));
            // Without a rollout, it is one the user has not used yet.
            let is_main = rollout.as_ref().is_none_or(Rollout::is_main);
            if named(&lock.0, LOCK).is_none() || !is_main {
                self.others.borrow_mut().insert(lock);
                continue;
            }
            found = true;
            if rollout.is_some() {
                self.opened.set(self.opened.get().max(Some(lock.1)));
            }
        }
        found
    }

    fn locks(&self) -> Vec<(String, SystemTime)> {
        fs::read_dir(self.folder())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let thread = name.strip_suffix(LOCK)?;
                Some((thread.to_owned(), entry.metadata().ok()?.modified().ok()?))
            })
            .filter(|(thread, _)| !thread.starts_with('.'))
            .collect()
    }

    /// `None` without `lsof`: then only the hook tells.
    fn open_files(pid: u32) -> Option<Vec<PathBuf>> {
        let cmd = Cmd::new("lsof", LSOF).args(["-F", "n", "-a", "-p", &pid.to_string()]);
        let output = System.run(&cmd).ok()?;
        Some(
            output
                .stdout
                .lines()
                .filter_map(|line| line.strip_prefix('n'))
                .map(PathBuf::from)
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::SystemTime;

    use super::Threads;

    struct Codex {
        _tmp: tempfile::TempDir,
        day: PathBuf,
        threads: Threads,
    }

    fn codex() -> Codex {
        let tmp = tempfile::tempdir().unwrap();
        let day = tmp.path().join("sessions/2026/12/30");
        fs::create_dir_all(&day).unwrap();
        let threads = Threads::beside(&day.join("rollout-x-main.jsonl")).unwrap();
        fs::create_dir_all(threads.folder()).unwrap();
        Codex {
            _tmp: tmp,
            day,
            threads,
        }
    }

    impl Codex {
        fn lock(&self, thread: &str) -> PathBuf {
            let file = self.threads.folder().join(format!("{thread}.lock"));
            fs::write(&file, "").unwrap();
            file
        }

        fn rollout(&self, thread: &str, meta: &str) -> PathBuf {
            let file = self.day.join(format!("rollout-x-{thread}.jsonl"));
            fs::write(&file, format!("{{\"payload\":{meta}}}\n")).unwrap();
            file
        }

        fn has_opened_another(&self, open: &[&Path]) -> bool {
            let open: Vec<PathBuf> = open.iter().map(|file| file.to_path_buf()).collect();
            let new = self.threads.new_locks("main", SystemTime::UNIX_EPOCH);
            self.threads.is_conversation_among(new, &open)
        }
    }

    #[test]
    fn only_a_conversation_our_own_codex_opened_counts() {
        let codex = codex();
        let main = codex.lock("main");
        assert!(!codex.has_opened_another(&[&main]));
        codex.lock("anothers");
        assert!(!codex.has_opened_another(&[&main]), "another Codex's");

        let mut open = vec![main];
        for (thread, meta) in [
            (
                "sub",
                r#"{"source":{"subagent":"review"},"thread_source":"subagent"}"#,
            ),
            (
                "side",
                r#"{"source":"cli","attached_thread":true,"thread_source":"tui_side_chat"}"#,
            ),
        ] {
            open.push(codex.lock(thread));
            open.push(codex.rollout(thread, meta));
        }
        let mut open: Vec<&Path> = open.iter().map(PathBuf::as_path).collect();
        assert!(!codex.has_opened_another(&open));

        let fork = codex.lock("fork");
        let rollout = codex.rollout("fork", r#"{"source":"cli","thread_source":"user"}"#);
        open.extend([fork.as_path(), rollout.as_path()]);
        assert!(codex.has_opened_another(&open));
        fs::remove_file(&fork).unwrap();
        assert!(!codex.has_opened_another(&open), "closed since");

        let unused = codex.lock("unused");
        open.push(&unused);
        assert!(codex.has_opened_another(&open));
        let now = SystemTime::now();
        assert!(
            codex.threads.new_locks("main", now).is_empty(),
            "a turn ran since"
        );
    }
}
