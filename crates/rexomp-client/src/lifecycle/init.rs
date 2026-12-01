//! The project's init script beside a new worker (§7.5, E-W3, E-P1).
//!
//! The Init pane opens in the terminals column through the layout engine, and runs the script
//! on the pty runner: a real tty (colors), Ctrl-C reaches it, and its own session lets reinit stop
//! it whole. State lives in `inits/<slug>/`: `meta.json`, `log`, `log.1`, `exit`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use rexomp_domain::ops::Op;
use rexomp_domain::state::{PaneKind, Worker, WorkerStatus};
use rexomp_exec::Process;
use rexomp_store::atomic::Atomic;
use serde::{Deserialize, Serialize};

use super::{Console, Ctx, Failure};
use crate::layout::LayoutExec;
use crate::pane::PaneSpec;

pub const SCRIPT: &str = "init.sh";
pub const CLEANUP: &str = "init-cleanup.sh";
const POLL: Duration = Duration::from_millis(250);
const CLOSE_AFTER_SUCCESS: Duration = Duration::from_secs(15);
/// Reinit's escalation (§9): SIGINT, then SIGTERM, then SIGKILL, each with its wait.
const STOPS: [(i32, &str, Duration); 3] = [
    (libc::SIGINT, "INT", Duration::from_secs(10)),
    (libc::SIGTERM, "TERM", Duration::from_secs(5)),
    (libc::SIGKILL, "KILL", Duration::from_secs(3)),
];

#[derive(Clone, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Meta {
    pub retries: u32,
    /// Reinit is stopping the init: its exit is not the init's result.
    pub restarting: bool,
    /// Reinit is done: the runner may start the next run.
    #[serde(default)]
    pub ready: bool,
    pub runner_pid: Option<u32>,
    pub child_pgid: Option<u32>,
}

/// `inits/<slug>/`.
pub struct InitFiles {
    dir: PathBuf,
    tmp: PathBuf,
}

impl InitFiles {
    pub fn new(ctx: &Ctx<'_>, slug: &str) -> InitFiles {
        InitFiles {
            dir: ctx.dir.path().join("inits").join(slug),
            tmp: ctx.dir.tmp(),
        }
    }

    pub fn at(state_dir: &Path, slug: &str) -> InitFiles {
        InitFiles {
            dir: state_dir.join("inits").join(slug),
            tmp: state_dir.join("tmp"),
        }
    }

    pub fn exists(&self) -> bool {
        self.dir.is_dir()
    }

    pub fn log(&self) -> PathBuf {
        self.dir.join("log")
    }

    pub fn meta(&self) -> Meta {
        fs::read(self.dir.join("meta.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn set_meta(&self, meta: &Meta) -> io::Result<()> {
        let bytes = serde_json::to_vec(meta).map_err(io::Error::other)?;
        Atomic::write(&self.tmp, &self.dir.join("meta.json"), &bytes)
    }

    pub fn update(&self, change: impl FnOnce(&mut Meta)) -> io::Result<Meta> {
        let mut meta = self.meta();
        change(&mut meta);
        self.set_meta(&meta)?;
        Ok(meta)
    }

    pub fn exit(&self) -> Option<i32> {
        fs::read_to_string(self.dir.join("exit"))
            .ok()?
            .trim()
            .parse()
            .ok()
    }

    fn set_exit(&self, code: i32) -> io::Result<()> {
        Atomic::write(
            &self.tmp,
            &self.dir.join("exit"),
            format!("{code}\n").as_bytes(),
        )
    }

    /// A fresh dir for a new worker.
    pub fn reset(&self) -> io::Result<()> {
        match fs::remove_dir_all(&self.dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        fs::create_dir_all(&self.dir)?;
        self.set_meta(&Meta::default())
    }

    /// Before a retry: `log` → `log.1`, no `exit`.
    fn rotate(&self) -> io::Result<()> {
        let _ = fs::rename(self.log(), self.dir.join("log.1"));
        match fs::remove_file(self.dir.join("exit")) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    pub fn remove(&self) -> io::Result<()> {
        match fs::remove_dir_all(&self.dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// The last `n` lines of the log, carriage returns removed.
    pub fn tail(&self, n: usize) -> Vec<String> {
        let text = fs::read_to_string(self.log()).unwrap_or_default();
        let lines: Vec<String> = text.lines().map(|line| line.replace('\r', "")).collect();
        lines[lines.len().saturating_sub(n)..].to_vec()
    }
}

pub struct Init;

impl Init {
    /// Opens the Init pane in the worker's terminals column and records its row. No script, no
    /// pane. Returns the pane's block.
    pub fn open(
        ctx: &Ctx<'_>,
        worker: &Worker,
        block: &str,
        label: &str,
    ) -> Result<Option<String>, Failure> {
        if ctx.script(SCRIPT).is_none() {
            return Ok(None);
        }
        let argv = ctx.pane_argv(
            &[
                ("REXOMP_SLUG", worker.slug.clone()),
                ("REXOMP_WORKTREE_PATH", worker.worktree.clone()),
            ],
            &["_init-run", &worker.slug],
        );
        let spec = PaneSpec {
            anchor: block.to_owned(),
            kind: PaneKind::Init,
            label: label.to_owned(),
            key: None,
            argv,
            cwd: PathBuf::from(&worker.worktree),
            band_pct: None,
        };
        Ok(Some(LayoutExec::open(ctx, &spec)?.block))
    }

    /// `init-wait` (§7.5): waits for the init's exit while no restart is under way, then prints
    /// its last lines. Returns the init's exit code.
    pub fn wait(ctx: &Ctx<'_>, slug: &str, console: &mut dyn Console) -> Result<i32, Failure> {
        if ctx.script(SCRIPT).is_none() {
            console.out(&format!("rexomp: no init for {}", ctx.project));
            return Ok(0);
        }
        let files = InitFiles::new(ctx, slug);
        if !files.exists() {
            return Err(Failure::new(
                1,
                format!("no init state for {slug}: run reinit {slug}"),
            ));
        }
        loop {
            let meta = files.meta();
            if !meta.restarting
                && let Some(code) = files.exit()
            {
                console.out(&format!(
                    "rexomp: init exited with {code}; last lines of {}:",
                    files.log().display()
                ));
                files.tail(30).iter().for_each(|line| console.out(line));
                return Ok(code);
            }
            let runner_gone = meta.runner_pid.is_some_and(|pid| !Process::alive(pid));
            if runner_gone && !meta.restarting && files.exit().is_none() {
                return Err(Failure::new(
                    1,
                    format!(
                        "the init of {slug} stopped without an exit code (pane closed?): run reinit {slug}"
                    ),
                ));
            }
            thread::sleep(POLL);
        }
    }

    /// `reinit [slug]` (§9): stops a running init (INT, TERM, KILL by process group), runs
    /// `init-cleanup.sh` after a KILL, then restarts it in its pane, or in a new pane when the
    /// old one is gone.
    pub fn restart(ctx: &Ctx<'_>, slug: &str, console: &mut dyn Console) -> Result<(), Failure> {
        let state = ctx.state()?;
        let worker = ctx.worker(&state, slug)?;
        if worker.status != WorkerStatus::Active {
            return Err(Failure::new(1, format!("worker {slug} is not active")));
        }
        if !Path::new(&worker.worktree).is_dir() {
            return Err(Failure::new(
                1,
                format!("the worktree of {slug} is gone: {}", worker.worktree),
            ));
        }
        let Some(script) = ctx.script(SCRIPT) else {
            return Err(Failure::new(1, format!("no {SCRIPT} for {}", ctx.project)));
        };
        let files = InitFiles::new(ctx, slug);
        if !files.exists() {
            files.reset().map_err(|e| Failure::new(1, e.to_string()))?;
        }
        let io = |error: io::Error| Failure::new(1, format!("{}: {error}", files.dir.display()));
        let meta = files.update(|meta| meta.restarting = true).map_err(io)?;
        let mut killed = false;
        if let Some(pgid) = meta.child_pgid.filter(|pgid| Process::group_alive(*pgid)) {
            console.out(&format!("stopping the running init of {slug}"));
            for (signal, name, wait) in STOPS {
                let _ = Process::signal_group(pgid, signal);
                let start = Instant::now();
                while Process::group_alive(pgid) && start.elapsed() < wait {
                    thread::sleep(POLL);
                }
                if !Process::group_alive(pgid) {
                    killed = name == "KILL";
                    break;
                }
            }
        }
        if killed && let Some(cleanup) = ctx.script(CLEANUP) {
            console.out(&format!("init was killed: running {}", cleanup.display()));
            let status = Command::new(&cleanup)
                .current_dir(&worker.worktree)
                .envs(Self::env(ctx, &worker))
                .stdin(Stdio::null())
                .status();
            if !status.is_ok_and(|status| status.success()) {
                console.warn(&format!("rexomp: {CLEANUP} failed; restarting anyway"));
            }
        }
        files.rotate().map_err(io)?;
        let meta = files
            .update(|meta| {
                meta.retries += 1;
                meta.child_pgid = None;
            })
            .map_err(io)?;
        let label = format!("Init (retry {})", meta.retries);
        let runner_alive = meta.runner_pid.is_some_and(Process::alive);
        let pane = state.panes.iter().find(|pane| {
            pane.kind == PaneKind::Init && Some(&pane.anchor) == worker.block.as_ref()
        });
        if runner_alive {
            if let Some(pane) = pane {
                let _ = ctx.rex.block_rename(&pane.block, &label);
            }
            files.update(|meta| meta.ready = true).map_err(io)?;
            console.out(&format!(
                "init of {slug} restarted in its Init pane ({})",
                script.display()
            ));
            return Ok(());
        }
        files.update(|meta| meta.restarting = false).map_err(io)?;
        if let Some(pane) = pane {
            let _ = ctx.rex.block_close(&pane.block);
            ctx.queue(Op::PaneClosed {
                pane_id: pane.pane_id.clone(),
            })?;
        }
        let Some(block) = worker.block.clone() else {
            return Err(Failure::new(
                1,
                format!("worker {slug} has no tab: run respawn {slug} first"),
            ));
        };
        Self::open(ctx, &worker, &block, &label)?;
        console.out(&format!(
            "init of {slug} restarted in a new pane ({})",
            script.display()
        ));
        Ok(())
    }

    /// The init's environment: rexomp's names, plus eclips' for imported scripts.
    pub fn env(ctx: &Ctx<'_>, worker: &Worker) -> Vec<(String, String)> {
        Self::env_for(
            &ctx.root,
            &worker.worktree,
            &worker.slug,
            ctx.dir.path(),
            &ctx.project,
        )
    }

    pub fn env_for(
        root: &Path,
        worktree: &str,
        slug: &str,
        state: &Path,
        project: &str,
    ) -> Vec<(String, String)> {
        let root = root.display().to_string();
        let state = state.display().to_string();
        [
            ("REXOMP_ROOT_PATH", root.clone()),
            ("REXOMP_WORKTREE_PATH", worktree.to_owned()),
            ("REXOMP_SLUG", slug.to_owned()),
            ("REXOMP_STATE", state),
            ("REXOMP_PROJECT", project.to_owned()),
            ("REXOMP_ROLE", "worker".to_owned()),
            ("ECLIPS_ROOT_PATH", root),
            ("ECLIPS_WORKTREE_PATH", worktree.to_owned()),
            ("ECLIPS_SLUG", slug.to_owned()),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
    }
}

/// Runs a command on a pty (the bin's `rexomp-pty`, which this crate may not depend on, §11).
pub trait PtyRun {
    /// Returns the exit code and whether the pane hung up; `started` gets the child's pid, its
    /// process group.
    fn run(
        &self,
        argv: &[String],
        cwd: &Path,
        env: &[(String, String)],
        log: &Path,
        started: &mut dyn FnMut(u32),
    ) -> io::Result<(i32, bool)>;
}

/// The Init pane's process (`_init-run <slug>`): runs the script, records its exit, restarts it
/// on reinit, and closes 15 s after a success.
pub struct InitRunner;

impl InitRunner {
    pub fn run(
        files: &InitFiles,
        script: &Path,
        worktree: &Path,
        env: &[(String, String)],
        pty: &dyn PtyRun,
    ) -> io::Result<()> {
        // SAFETY: getppid(2) cannot fail.
        let parent = unsafe { libc::getppid() };
        loop {
            let meta = files.update(|meta| {
                meta.runner_pid = Some(std::process::id());
                meta.child_pgid = None;
            })?;
            let label = if meta.retries == 0 {
                String::new()
            } else {
                format!(" (retry {})", meta.retries)
            };
            println!("\x1b[1m$ {}{label}\x1b[0m", script.display());
            let argv: Vec<String> = if Self::executable(script) {
                vec![script.display().to_string()]
            } else {
                vec!["/bin/sh".to_owned(), script.display().to_string()]
            };
            let mut started = |pgid| {
                let _ = files.update(|meta| meta.child_pgid = Some(pgid));
            };
            let (code, hung_up) = match pty.run(&argv, worktree, env, &files.log(), &mut started) {
                Ok(ran) => ran,
                Err(error) => {
                    println!("rexomp: cannot run {}: {error}", script.display());
                    (127, false)
                }
            };
            let restarting = files.meta().restarting;
            if hung_up {
                if !restarting {
                    files.set_exit(code)?;
                }
                return Ok(());
            }
            if restarting {
                println!("── init stopped (exit {code}), restarting ──");
                if Self::wait_restart(files, None, parent) {
                    continue;
                }
                return Ok(());
            }
            files.set_exit(code)?;
            let limit = if code == 0 {
                println!("── init done (exit 0) ── closing in 15 s");
                Some(CLOSE_AFTER_SUCCESS)
            } else {
                println!("── init done (exit {code}) ── reinit runs it again");
                None
            };
            if !Self::wait_restart(files, limit, parent) {
                return Ok(());
            }
        }
    }

    /// Waits until reinit is done with a restart; `false` when `limit` passed with none asked,
    /// or when the pane host is gone (the pane was closed).
    fn wait_restart(files: &InitFiles, limit: Option<Duration>, parent: libc::pid_t) -> bool {
        let start = Instant::now();
        loop {
            let meta = files.meta();
            if meta.ready {
                let _ = files.update(|meta| {
                    meta.restarting = false;
                    meta.ready = false;
                });
                return true;
            }
            if !meta.restarting && limit.is_some_and(|limit| start.elapsed() >= limit) {
                return false;
            }
            // SAFETY: getppid(2) cannot fail.
            if unsafe { libc::getppid() } != parent {
                return false;
            }
            thread::sleep(POLL);
        }
    }

    fn executable(path: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
    }
}
