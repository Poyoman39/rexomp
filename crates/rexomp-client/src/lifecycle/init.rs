//! The init of a new rexompTab (§7.5, E-W3, E-P1): what the init sources give (the `scripts`
//! plugin's `init.sh`, the `zed` plugin's `create_worktree` tasks, any other plugin's).
//!
//! The Init pane opens in the terminals column through the layout engine, and runs the commands
//! on the pty runner: a real tty (colors), Ctrl-C reaches it, and its own session lets reinit stop
//! it whole. State lives in `inits/<slug>/`: `meta.json`, `log`, `log.1`, `exit`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use rexomp_domain::ops::Op;
use rexomp_domain::state::{PaneKind, RexompTab, RexompTabStatus};
use rexomp_exec::atomic::Atomic;
use rexomp_exec::{Cmd, Process, Runner, System};
use rexomp_plugin::api::InitCommand;
use rexomp_pty::{Ending, Pty, Spec};
use serde::{Deserialize, Serialize};

use super::{Console, Ctx, Failure, rexomp_tab_json};
use crate::layout::LayoutExec;
use crate::pane::PaneSpec;

const POLL: Duration = Duration::from_millis(250);
const CLOSE_AFTER_SUCCESS: Duration = Duration::from_secs(15);
const CLEANUP_DEADLINE: Duration = Duration::from_secs(60);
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
    /// What the Init pane runs, in order, resolved when it opens or restarts.
    #[serde(default)]
    pub commands: Vec<InitCommand>,
}

/// `inits/<slug>/`.
pub struct InitFiles {
    dir: PathBuf,
    tmp: PathBuf,
    lock: PathBuf,
}

impl InitFiles {
    pub fn new(ctx: &Ctx<'_>, slug: &str) -> InitFiles {
        InitFiles {
            dir: ctx.dir.path().join("inits").join(slug),
            tmp: ctx.dir.tmp(),
            lock: InitLock::path(ctx.dir.path()),
        }
    }

    pub fn at(state_dir: &Path, slug: &str) -> InitFiles {
        InitFiles {
            dir: state_dir.join("inits").join(slug),
            tmp: state_dir.join("tmp"),
            lock: InitLock::path(state_dir),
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
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join("meta.lock"))?;
        lock.lock()?;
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

    /// A fresh dir for a new rexompTab.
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

pub struct InitLock;

impl InitLock {
    fn path(state_dir: &Path) -> PathBuf {
        state_dir.join("inits.lock")
    }

    fn open(path: &Path) -> io::Result<fs::File> {
        fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
    }

    pub fn exclusive(state_dir: &Path) -> io::Result<fs::File> {
        let file = Self::open(&Self::path(state_dir))?;
        file.lock()?;
        Ok(file)
    }

    fn shared(path: &Path) -> io::Result<fs::File> {
        let file = Self::open(path)?;
        if file.try_lock_shared().is_err() {
            println!("waiting for the ready worktree's init to finish");
            file.lock_shared()?;
        }
        Ok(file)
    }
}

pub struct Init;

impl Init {
    /// The init sources' commands for `rexompTab`, and why some source gave none.
    pub fn commands(ctx: &Ctx<'_>, rexomp_tab: &RexompTab) -> (Vec<InitCommand>, Vec<String>) {
        ctx.plugins.init_commands(&rexomp_tab_json(rexomp_tab))
    }

    /// Opens the Init pane in the rexompTab's terminals column and records its row. No command, no
    /// pane. Returns the pane's block.
    pub fn open(
        ctx: &Ctx<'_>,
        rexomp_tab: &RexompTab,
        block: &str,
        label: &str,
    ) -> Result<Option<String>, Failure> {
        let (commands, _) = Self::commands(ctx, rexomp_tab);
        if commands.is_empty() {
            return Ok(None);
        }
        InitFiles::new(ctx, &rexomp_tab.slug)
            .update(|meta| meta.commands = commands)
            .map_err(|e| Failure::new(1, e.to_string()))?;
        let argv = ctx.pane_argv(
            &[
                ("REXOMP_SLUG", rexomp_tab.slug.clone()),
                ("REXOMP_WORKTREE_PATH", rexomp_tab.worktree.clone()),
            ],
            &["_init-run", &rexomp_tab.slug],
        );
        let spec = PaneSpec {
            anchor: block.to_owned(),
            kind: PaneKind::Init,
            label: label.to_owned(),
            key: None,
            rows: None,
            argv,
            cwd: PathBuf::from(&rexomp_tab.worktree),
        };
        Ok(Some(LayoutExec::open(ctx, &spec)?.block))
    }

    /// `init-wait` (§7.5): waits for the init's exit while no restart is under way, then prints
    /// its last lines. Returns the init's exit code.
    pub fn wait(ctx: &Ctx<'_>, slug: &str, console: &mut dyn Console) -> Result<i32, Failure> {
        let files = InitFiles::new(ctx, slug);
        if files.exists() && files.meta().commands.is_empty() {
            console.out(&format!("rexomp: no init for {}", ctx.project));
            return Ok(0);
        }
        if !files.exists() {
            let state = ctx.state()?;
            let rexomp_tab = ctx.rexomp_tab(&state, slug)?;
            if rexomp_tab.in_place {
                console.out(&format!(
                    "rexomp: {slug} runs in the main checkout: it has no init"
                ));
                return Ok(0);
            }
            if Self::commands(ctx, &rexomp_tab).0.is_empty() {
                console.out(&format!("rexomp: no init for {}", ctx.project));
                return Ok(0);
            }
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
        let rexomp_tab = ctx.rexomp_tab(&state, slug)?;
        if rexomp_tab.in_place {
            return Err(Failure::new(
                1,
                format!(
                    "rexompTab {slug} runs in the main checkout (spawn.worktree = false): it has no init"
                ),
            ));
        }
        if rexomp_tab.status != RexompTabStatus::Active {
            return Err(Failure::new(1, format!("rexompTab {slug} is not active")));
        }
        if !Path::new(&rexomp_tab.worktree).is_dir() {
            return Err(Failure::new(
                1,
                format!("the worktree of {slug} is gone: {}", rexomp_tab.worktree),
            ));
        }
        let (commands, warnings) = Self::commands(ctx, &rexomp_tab);
        warnings
            .iter()
            .for_each(|warning| console.warn(&format!("rexomp: {warning}")));
        if commands.is_empty() {
            return Err(Failure::new(1, format!("no init for {}", ctx.project)));
        }
        let what = commands
            .iter()
            .map(|c| c.label.as_str())
            .collect::<Vec<_>>()
            .join(", ");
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
        if killed {
            for cleanup in ctx
                .plugins
                .cleanup_commands(&rexomp_tab_json(&rexomp_tab))
                .0
            {
                console.out(&format!("init was killed: running {}", cleanup.label));
                let Some((program, args)) = cleanup.argv.split_first() else {
                    continue;
                };
                let cmd = Self::env(ctx, &rexomp_tab)
                    .iter()
                    .map(|(key, value)| (key, value))
                    .chain(&cleanup.env)
                    .fold(Cmd::new(program, CLEANUP_DEADLINE), |cmd, (key, value)| {
                        cmd.env(key, value)
                    })
                    .args(args)
                    .cwd(Self::cwd(&rexomp_tab.worktree, &cleanup));
                if !System.run(&cmd).is_ok_and(|output| output.success()) {
                    console.warn(&format!(
                        "rexomp: {} failed; restarting anyway",
                        cleanup.label
                    ));
                }
            }
        }
        files.rotate().map_err(io)?;
        let meta = files
            .update(|meta| {
                meta.retries += 1;
                meta.child_pgid = None;
                meta.commands = commands;
            })
            .map_err(io)?;
        let label = format!("Init (retry {})", meta.retries);
        let runner_alive = meta.runner_pid.is_some_and(Process::alive);
        let pane = state.panes.iter().find(|pane| {
            pane.kind == PaneKind::Init && Some(&pane.anchor) == rexomp_tab.block.as_ref()
        });
        if runner_alive {
            if let Some(pane) = pane {
                let _ = ctx.rex.block_rename(&pane.block, &label);
            }
            files.update(|meta| meta.ready = true).map_err(io)?;
            console.out(&format!(
                "init of {slug} restarted in its Init pane ({what})"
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
        let Some(block) = rexomp_tab.block.clone() else {
            return Err(Failure::new(
                1,
                format!("rexompTab {slug} has no tab: run respawn {slug} first"),
            ));
        };
        Self::open(ctx, &rexomp_tab, &block, &label)?;
        console.out(&format!("init of {slug} restarted in a new pane ({what})"));
        Ok(())
    }

    /// Where a command runs: its `cwd` inside the worktree, else the worktree.
    pub fn cwd(worktree: &str, command: &InitCommand) -> PathBuf {
        command.cwd.as_deref().map_or_else(
            || PathBuf::from(worktree),
            |cwd| Path::new(worktree).join(cwd),
        )
    }

    /// The init's environment.
    pub fn env(ctx: &Ctx<'_>, rexomp_tab: &RexompTab) -> Vec<(String, String)> {
        Self::env_for(
            &ctx.root,
            &rexomp_tab.worktree,
            &rexomp_tab.slug,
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
            ("REXOMP_ROOT_PATH", root),
            ("REXOMP_WORKTREE_PATH", worktree.to_owned()),
            ("REXOMP_SLUG", slug.to_owned()),
            ("REXOMP_STATE", state),
            ("REXOMP_PROJECT", project.to_owned()),
            ("REXOMP_ROLE", "rexomp_tab".to_owned()),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
    }
}

/// The Init pane's process (`_init-run <slug>`): runs the commands one after the other, records
/// the exit, restarts on reinit, and closes 15 s after a success.
pub struct InitRunner;

impl InitRunner {
    pub fn run(files: &InitFiles, worktree: &Path, env: &[(String, String)]) -> io::Result<()> {
        let parent = std::os::unix::process::parent_id();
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
            let lock = InitLock::shared(&files.lock)?;
            let (mut code, mut hung_up) = (0, false);
            for command in &meta.commands {
                println!("\x1b[1m$ {}{label}\x1b[0m", command.label);
                let started = |pgid| {
                    let _ = files.update(|meta| meta.child_pgid = Some(pgid));
                };
                let mut env = env.to_vec();
                env.extend(command.env.clone());
                let cwd = Init::cwd(&worktree.display().to_string(), command);
                let log = files.log();
                let spec = Spec {
                    argv: &command.argv,
                    cwd: &cwd,
                    env: &env,
                    log: &log,
                    owner: None,
                    watch: None,
                    interactive: true,
                    inject: None,
                    activity: None,
                };
                (code, hung_up) = match Pty::run(spec, started) {
                    Ok(outcome) => (outcome.code, outcome.ending == Ending::PaneClosed),
                    Err(error) => {
                        println!("rexomp: cannot run {}: {error}", command.label);
                        (127, false)
                    }
                };
                if code != 0 || hung_up || files.meta().restarting {
                    break;
                }
            }
            drop(lock);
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
    fn wait_restart(files: &InitFiles, limit: Option<Duration>, parent: u32) -> bool {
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
            if std::os::unix::process::parent_id() != parent {
                return false;
            }
            thread::sleep(POLL);
        }
    }
}
