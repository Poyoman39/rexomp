//! `rexomp term` (§15.3, Spec §6.1): a named omp job runs in a service pane, and the job mirrors
//! its output so omp sees it. State lives in `terms/<label>-<ts>-<pid>/`: `meta.json`, `log`
//! (raw pane output) and `exit`.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};

use rexomp_domain::state::PaneKind;
use rexomp_exec::Process;
use rexomp_store::atomic::Atomic;
use rexomp_store::paths::StateDir;
use serde::{Deserialize, Serialize};

use crate::layout::LayoutExec;
use crate::lifecycle::{Ctx, Failure};
use crate::pane::PaneSpec;
use crate::view::Tail;

#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct TermMeta {
    pub label: String,
    /// One shell command line, run with `$SHELL -c`.
    pub cmd: String,
    pub cwd: PathBuf,
    /// `rexomp term`: its exit hangs the service up (Spec lesson 13).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner_pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_pgid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TermState {
    Running,
    Exited(i32),
}

/// `terms/<label>-<ts>-<pid>/`.
pub struct TermDir {
    path: PathBuf,
}

impl TermDir {
    /// Finished terms are deleted this long after their exit.
    pub const KEEP_MS: u64 = 7 * 24 * 3_600_000;

    /// A fresh dir with its meta and an empty log; terms that exited over `KEEP_MS` before
    /// `now_ms` are deleted first.
    pub fn create(dir: &StateDir, meta: &TermMeta, now_ms: u64) -> io::Result<TermDir> {
        let terms = dir.path().join("terms");
        Self::prune(&terms, now_ms);
        let name = format!(
            "{}-{now_ms}-{}",
            Self::sanitize(&meta.label),
            std::process::id()
        );
        let term = TermDir {
            path: terms.join(name),
        };
        fs::create_dir_all(&term.path)?;
        File::create(term.log())?;
        term.set_meta(meta)?;
        Ok(term)
    }

    fn prune(terms: &Path, now_ms: u64) {
        let Ok(entries) = fs::read_dir(terms) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let exited = fs::metadata(path.join("exit"))
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                .and_then(|at| u64::try_from(at.as_millis()).ok());
            if exited.is_some_and(|at| now_ms.saturating_sub(at) > Self::KEEP_MS) {
                let _ = fs::remove_dir_all(path);
            }
        }
    }

    pub fn open(path: &Path) -> TermDir {
        TermDir {
            path: path.to_owned(),
        }
    }

    pub fn latest(dir: &StateDir, slug: &str, label: &str) -> Option<TermDir> {
        let prefix = format!("{}-", Self::sanitize(label));
        fs::read_dir(dir.path().join("terms"))
            .ok()?
            .flatten()
            .filter_map(|entry| {
                let started = entry
                    .file_name()
                    .to_str()?
                    .strip_prefix(&prefix)?
                    .rsplit('-')
                    .nth(1)?
                    .parse::<u64>()
                    .ok()?;
                Some((started, TermDir { path: entry.path() }))
            })
            .filter(|(_, term)| {
                term.meta()
                    .is_ok_and(|meta| meta.slug.as_deref() == Some(slug) && meta.label == label)
            })
            .max_by_key(|(started, _)| *started)
            .map(|(_, term)| term)
    }

    pub fn state(&self) -> Option<TermState> {
        match self.exit() {
            Some(code) => Some(TermState::Exited(code)),
            None => self
                .meta()
                .ok()?
                .runner_pid
                .is_none_or(Process::alive)
                .then_some(TermState::Running),
        }
    }

    /// Characters outside `A-Za-z0-9._-` become `_`; no trailing `_`, no leading `.`.
    pub fn sanitize(label: &str) -> String {
        let name: String = label
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "._-".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let name = name.trim_end_matches('_').trim_start_matches('.');
        if name.is_empty() {
            "term".to_owned()
        } else {
            name.to_owned()
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn log(&self) -> PathBuf {
        self.path.join("log")
    }

    pub fn exit_path(&self) -> PathBuf {
        self.path.join("exit")
    }

    pub fn exists(&self) -> bool {
        self.path.is_dir()
    }

    pub fn exit(&self) -> Option<i32> {
        fs::read_to_string(self.exit_path())
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    pub fn meta(&self) -> io::Result<TermMeta> {
        let bytes = fs::read(self.path.join("meta.json"))?;
        serde_json::from_slice(&bytes).map_err(io::Error::other)
    }

    pub fn set_meta(&self, meta: &TermMeta) -> io::Result<()> {
        let bytes = serde_json::to_vec(meta).map_err(io::Error::other)?;
        Atomic::write(&self.path, &self.path.join("meta.json"), &bytes)
    }

    pub fn update(&self, change: impl FnOnce(&mut TermMeta)) -> io::Result<()> {
        let mut meta = self.meta()?;
        change(&mut meta);
        self.set_meta(&meta)
    }
}

pub struct Term;

impl Term {
    const POLL: Duration = Duration::from_millis(250);
    const STOP_WAIT: Duration = Duration::from_secs(5);

    /// Opens the service pane for `term` in the terminals column beside `anchor`.
    pub fn open(ctx: &Ctx<'_>, term: &TermDir, anchor: &str) -> Result<String, Failure> {
        let meta = term
            .meta()
            .map_err(|e| Failure::new(1, format!("{}: {e}", term.path.display())))?;
        let spec = PaneSpec {
            anchor: anchor.to_owned(),
            kind: PaneKind::Service,
            label: format!("Run: {}", meta.label),
            key: None,
            rows: None,
            argv: ctx.pane_argv(&[], &["_term-run", &term.path.display().to_string()]),
            cwd: meta.cwd.clone(),
        };
        let opened = LayoutExec::open(ctx, &spec)?;
        let _ = term.update(|meta| meta.block = Some(opened.block.clone()));
        Ok(opened.block)
    }

    /// Mirrors the log to `out` from its start until `exit` exists or the dir is gone (129,
    /// Spec lesson 10). When `stop` is raised, stops the service and returns 143.
    pub fn follow(
        ctx: &Ctx<'_>,
        term: &TermDir,
        stop: &AtomicBool,
        out: &mut dyn Write,
    ) -> io::Result<i32> {
        let mut log = Tail::new(&term.log());
        loop {
            if stop.load(Ordering::Relaxed) {
                Self::stop(ctx, term, || Self::copy(&mut log, out))?;
                return Ok(143);
            }
            Self::copy(&mut log, out)?;
            if let Some(code) = term.exit() {
                Self::copy(&mut log, out)?;
                return Ok(code);
            }
            if !term.exists() {
                return Ok(129);
            }
            thread::sleep(Self::POLL);
        }
    }

    /// `term.stop` without a core: SIGUSR2 to the runner (INT, TERM, KILL on the service, exit
    /// 143), then waits up to 5 s for it. A pane not started yet is closed instead.
    pub fn stop(
        ctx: &Ctx<'_>,
        term: &TermDir,
        mut poll: impl FnMut() -> io::Result<()>,
    ) -> io::Result<()> {
        let meta = term.meta().unwrap_or_default();
        match meta.runner_pid.filter(|pid| Process::alive(*pid)) {
            Some(runner) => {
                let _ = Process::signal(runner, libc::SIGUSR2);
                let start = Instant::now();
                while term.exit().is_none() && term.exists() && start.elapsed() < Self::STOP_WAIT {
                    poll()?;
                    thread::sleep(Self::POLL);
                }
                poll()
            }
            None => {
                if let Some(block) = meta.block {
                    let _ = ctx.rex.block_close(&block);
                }
                Ok(())
            }
        }
    }

    fn copy(log: &mut Tail, out: &mut dyn Write) -> io::Result<()> {
        let mut buf = Vec::new();
        log.read(&mut buf)?;
        if !buf.is_empty() {
            out.write_all(&buf)?;
            out.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::AtomicBool;

    use super::{Term, TermDir, TermMeta};
    use crate::lifecycle::fakes::Scratch;

    #[test]
    fn labels_become_safe_dir_names() {
        assert_eq!(TermDir::sanitize("dev server"), "dev_server");
        assert_eq!(TermDir::sanitize(".hidden/x!!"), "hidden_x");
        assert_eq!(TermDir::sanitize("é"), "term");
    }

    #[test]
    fn follow_mirrors_the_log_then_returns_the_exit_or_129_once_the_dir_is_gone() {
        let scratch = Scratch::new();
        let ctx = scratch.master();
        let meta = TermMeta {
            label: "dev".to_owned(),
            cmd: "npm run dev".to_owned(),
            cwd: "/".into(),
            ..TermMeta::default()
        };
        let term = TermDir::create(&scratch.dir, &meta, 7).unwrap();
        fs::write(term.log(), "ready on :3000\n").unwrap();
        fs::write(term.exit_path(), "130\n").unwrap();
        let mut out = Vec::new();
        let code = Term::follow(&ctx, &term, &AtomicBool::new(false), &mut out).unwrap();
        assert_eq!(
            (code, out.as_slice()),
            (130, b"ready on :3000\n".as_slice())
        );

        let gone = TermDir::create(&scratch.dir, &meta, 8).unwrap();
        fs::remove_dir_all(gone.path()).unwrap();
        let code = Term::follow(&ctx, &gone, &AtomicBool::new(false), &mut Vec::new()).unwrap();
        assert_eq!(code, 129);
    }

    #[test]
    fn a_new_term_deletes_the_terms_that_exited_over_a_week_ago() {
        let scratch = Scratch::new();
        let meta = TermMeta {
            label: "dev".to_owned(),
            ..TermMeta::default()
        };
        let exited = TermDir::create(&scratch.dir, &meta, 1).unwrap();
        fs::write(exited.exit_path(), "0\n").unwrap();
        let running = TermDir::create(&scratch.dir, &meta, 2).unwrap();
        let exit_ms = fs::metadata(exited.exit_path())
            .unwrap()
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        TermDir::create(&scratch.dir, &meta, exit_ms + TermDir::KEEP_MS).unwrap();
        assert!(exited.exists() && running.exists());
        TermDir::create(&scratch.dir, &meta, exit_ms + TermDir::KEEP_MS + 1).unwrap();
        assert!(!exited.exists() && running.exists());
    }
}
