//! Pane host (§15.1): the program of every child pane. It runs the pane's command, records
//! when it finished, lingers as the kind asks (a handoff window for agents, a readable exit for
//! services), then records the close and asks for an equalize once Rex closed the block.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rexomp_domain::layout::Layout;
use rexomp_domain::ops::Op;
use rexomp_domain::state::{PaneKind, PaneState};
use rexomp_exec::atomic::Atomic;
use rexomp_exec::{Detached, Foreground};
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::paths::{STATE_ENV, StateDir};
use serde::{Deserialize, Serialize};

use crate::lifecycle::{Ctx, Failure};

/// What a pane runs: written by the executor, taken by the host (`handoff/<pane_id>.json`).
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PaneSpec {
    pub anchor: String,
    pub kind: PaneKind,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u16>,
    pub argv: Vec<String>,
    pub cwd: PathBuf,
}

/// A subagent of an agent's own harness, listed in its panel (`views/<key>.json`).
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Native {
    pub key: String,
    pub anchor: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    /// The harness's name for this kind of subagent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
    pub transcript: PathBuf,
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<u64>,
}

/// The files panes are driven through: specs handed over, done marks of views, and what a panel
/// lists instead of views.
pub struct PaneFiles;

impl PaneFiles {
    /// An ended native subagent whose panel never closed by itself is forgotten this much later.
    const NATIVE_KEPT_MS: u64 = 24 * 3_600_000;

    fn spec_path(dir: &StateDir, pane_id: &str) -> PathBuf {
        dir.path()
            .join("handoff")
            .join(format!("{}.json", Self::safe(pane_id)))
    }

    pub fn views(dir: &StateDir) -> PathBuf {
        dir.path().join("views")
    }

    fn done_path(dir: &StateDir, key: &str) -> PathBuf {
        Self::views(dir).join(format!("{}.done", Self::safe(key)))
    }

    fn native_path(dir: &StateDir, key: &str) -> PathBuf {
        Self::views(dir).join(format!("{}.json", Self::safe(key)))
    }

    fn safe(name: &str) -> String {
        name.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "-_.".contains(c) {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    }

    /// Written whole (tmp + rename), so the host never reads half a spec (Spec lesson 12).
    pub fn put(dir: &StateDir, pane_id: &str, spec: &PaneSpec) -> io::Result<()> {
        Self::write(dir, &Self::spec_path(dir, pane_id), spec)
    }

    fn write(dir: &StateDir, path: &Path, value: &impl Serialize) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            fs::create_dir_all(dir.tmp())?;
        }
        let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
        Atomic::write(&dir.tmp(), path, &bytes)
    }

    pub fn put_native(dir: &StateDir, native: &Native) -> io::Result<()> {
        Self::clear_done(dir, &native.key);
        Self::write(dir, &Self::native_path(dir, &native.key), native)
    }

    pub fn native(dir: &StateDir, key: &str) -> Option<Native> {
        serde_json::from_slice(&fs::read(Self::native_path(dir, key)).ok()?).ok()
    }

    /// The native subagents of the agent in `anchor`, by start.
    pub fn natives(dir: &StateDir, anchor: &str) -> Vec<Native> {
        let mut natives: Vec<Native> = Self::all_natives(dir)
            .filter(|native| native.anchor == anchor)
            .collect();
        natives.sort_by_key(|native| native.started_at);
        natives
    }

    fn all_natives(dir: &StateDir) -> impl Iterator<Item = Native> {
        fs::read_dir(Self::views(dir))
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|e| e == "json"))
            .filter_map(|path| serde_json::from_slice(&fs::read(path).ok()?).ok())
    }

    /// Drops the ended native subagents of `anchor`, and those any other agent left long ago.
    pub fn forget_natives(dir: &StateDir, anchor: &str, now: u64) {
        for native in Self::all_natives(dir) {
            let is_old = |at: u64| now.saturating_sub(at) > Self::NATIVE_KEPT_MS;
            if native
                .ended_at
                .is_some_and(|at| native.anchor == anchor || is_old(at))
            {
                let _ = fs::remove_file(Self::native_path(dir, &native.key));
                Self::clear_done(dir, &native.key);
            }
        }
    }

    /// The pending spec of `pane_id`, removed so it runs once.
    pub fn take(dir: &StateDir, pane_id: &str) -> Option<PaneSpec> {
        let path = Self::spec_path(dir, pane_id);
        let bytes = fs::read(&path).ok()?;
        let _ = fs::remove_file(&path);
        serde_json::from_slice(&bytes).ok()
    }

    pub fn discard(dir: &StateDir, pane_id: &str) {
        let _ = fs::remove_file(Self::spec_path(dir, pane_id));
    }

    /// `pane.done{key}`: the subagent behind `key` finished (§14.3).
    pub fn mark_done(dir: &StateDir, key: &str) -> io::Result<()> {
        if let Some(native) = Self::native(dir, key) {
            let ended = Native {
                ended_at: Some(SystemClock.millis()),
                ..native
            };
            Self::write(dir, &Self::native_path(dir, key), &ended)?;
        }
        let path = Self::done_path(dir, key);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
            fs::create_dir_all(dir.tmp())?;
        }
        Atomic::write(&dir.tmp(), &path, b"")
    }

    pub fn done(dir: &StateDir, key: &str) -> bool {
        Self::done_path(dir, key).exists()
    }

    pub fn clear_done(dir: &StateDir, key: &str) {
        let _ = fs::remove_file(Self::done_path(dir, key));
    }
}

/// What the host does once its child exited.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum AfterExit {
    Close,
    Linger {
        ms: u64,
        /// Wait for a handoff (agents: the planner reuses within 12 s of the 15 s).
        handoff: bool,
        /// Any key closes at once (services).
        any_key: bool,
        banner: Option<String>,
    },
}

pub struct Host;

impl Host {
    const POLL: Duration = Duration::from_millis(100);
    const FIRST_SPEC: Duration = Duration::from_secs(5);
    pub const CLEAR: &str = "\x1b[2J\x1b[3J\x1b[H";

    /// §15.1, §15.3 and OQ-12: agents wait for a handoff until their 15 s close; services show
    /// their exit for 15 s or until a key, unless the pane was closed or the job stopped (129,
    /// 143); the others close at once.
    pub fn after_exit(kind: PaneKind, code: i32, hangup: bool) -> AfterExit {
        if hangup {
            return AfterExit::Close;
        }
        match kind {
            PaneKind::Agent => AfterExit::Linger {
                ms: Layout::CLOSE_MS,
                handoff: true,
                any_key: false,
                banner: None,
            },
            PaneKind::Service if code != 129 && code != 143 => AfterExit::Linger {
                ms: Layout::CLOSE_MS,
                handoff: false,
                any_key: true,
                banner: Some(format!(
                    "\x1b[2m── exited ({code}) ── closing in 15 s, any key closes\x1b[0m"
                )),
            },
            PaneKind::Service
            | PaneKind::Ask
            | PaneKind::Onboarding
            | PaneKind::Init
            | PaneKind::Band
            | PaneKind::Panel
            | PaneKind::Sub => AfterExit::Close,
        }
    }

    /// `_pane <pane_id>`: runs specs until one ends without a handoff, then exits so Rex
    /// closes the block.
    pub fn run(ctx: &Ctx<'_>, pane_id: &str) -> Result<(), Failure> {
        let hangup = Arc::new(AtomicBool::new(false));
        for signal in [signal_hook::consts::SIGHUP, signal_hook::consts::SIGTERM] {
            signal_hook::flag::register(signal, Arc::clone(&hangup))
                .map_err(|e| Failure::new(1, format!("signals: {e}")))?;
        }
        let mut spec = Self::first_spec(ctx.dir, pane_id)?;
        let anchor = spec.anchor.clone();
        loop {
            let code = Self::child(&spec);
            if let Some(key) = &spec.key {
                PaneFiles::clear_done(ctx.dir, key);
            }
            let hung_up = hangup.load(Ordering::Relaxed);
            let next = match Self::after_exit(spec.kind, code, hung_up) {
                AfterExit::Close => None,
                AfterExit::Linger {
                    ms,
                    handoff,
                    any_key,
                    banner,
                } => {
                    if handoff {
                        let _ = ctx.queue(Op::PaneStateSet {
                            pane_id: pane_id.to_owned(),
                            state: PaneState::Idle,
                            done_at: Some(ctx.now()),
                        });
                    }
                    if let Some(banner) = banner {
                        println!("\r\n{banner}");
                    }
                    Self::linger(ctx.dir, pane_id, ms, handoff, any_key, &hangup)
                }
            };
            match next {
                Some(handed) => {
                    print!("{}", Self::CLEAR);
                    let _ = io::stdout().flush();
                    spec = handed;
                }
                None => break,
            }
        }
        // Hung up, the pane is closed or Rex stops, and then it comes back with this block: whoever
        // reads the layout next sees which. An agent that Rex restores closes what is left there.
        if !hangup.load(Ordering::Relaxed) {
            let _ = ctx.queue(Op::PaneClosed {
                pane_id: pane_id.to_owned(),
            });
        }
        Self::equalize_later(ctx, &anchor);
        Ok(())
    }

    fn first_spec(dir: &StateDir, pane_id: &str) -> Result<PaneSpec, Failure> {
        let start = Instant::now();
        loop {
            if let Some(spec) = PaneFiles::take(dir, pane_id) {
                return Ok(spec);
            }
            if start.elapsed() >= Self::FIRST_SPEC {
                return Err(Failure::new(1, format!("no command for pane {pane_id}")));
            }
            thread::sleep(Self::POLL);
        }
    }

    /// Runs the child as the pane's foreground job; its exit code, or 128 + its signal.
    fn child(spec: &PaneSpec) -> i32 {
        let Some((program, args)) = spec.argv.split_first() else {
            return 127;
        };
        let mut command = Command::new(program);
        command.args(args).current_dir(&spec.cwd);
        let status = match Foreground::spawn(&mut command) {
            Ok(mut child) => child.wait(),
            Err(error) => {
                println!("rexomp: cannot run {program}: {error}");
                return 127;
            }
        };
        Foreground::reclaim();
        status.map_or(127, rexomp_exec::exit_code)
    }

    /// Waits up to `ms` for a handoff, a key (when `any_key`) or a hangup, keys not echoed.
    fn linger(
        dir: &StateDir,
        pane_id: &str,
        ms: u64,
        handoff: bool,
        any_key: bool,
        hangup: &AtomicBool,
    ) -> Option<PaneSpec> {
        let _quiet = Quiet::enter();
        let deadline = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < deadline && !hangup.load(Ordering::Relaxed) {
            if handoff && let Some(spec) = PaneFiles::take(dir, pane_id) {
                Quiet::discard();
                return Some(spec);
            }
            if !any_key {
                thread::sleep(Self::POLL);
            } else if Quiet::key(Self::POLL) {
                return None;
            }
        }
        Quiet::discard();
        None
    }

    /// `_layout equalize <anchor>` 1 s later, detached so it outlives this pane (Spec lesson 15).
    pub fn equalize_later(ctx: &Ctx<'_>, anchor: &str) {
        let delay = Layout::EQUALIZE_DELAY_MS.to_string();
        let _ = fs::create_dir_all(ctx.dir.logs());
        let _ = Detached::spawn(
            &ctx.env.bin,
            ["_layout", "equalize", anchor, "--delay-ms", &delay],
            &[(STATE_ENV, ctx.dir.path().as_os_str())],
            Path::new("/"),
            &ctx.dir.logs().join("layout.log"),
        );
    }
}

/// The pane's tty without echo or line buffering while the host lingers, restored on drop.
struct Quiet(Option<libc::termios>);

impl Quiet {
    fn enter() -> Quiet {
        // SAFETY: termios calls on this process's stdin, with a zeroed struct they fill.
        unsafe {
            if libc::isatty(0) != 1 {
                return Quiet(None);
            }
            let mut saved: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut saved) != 0 {
                return Quiet(None);
            }
            let mut quiet = saved;
            quiet.c_lflag &= !(libc::ECHO | libc::ICANON);
            libc::tcsetattr(0, libc::TCSANOW, &quiet);
            Quiet(Some(saved))
        }
    }

    /// Whether a key arrived within `wait` (it is consumed).
    fn key(wait: Duration) -> bool {
        let mut fd = libc::pollfd {
            fd: 0,
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = libc::c_int::try_from(wait.as_millis()).unwrap_or(100);
        // SAFETY: poll(2) and read(2) on stdin with buffers owned here.
        unsafe {
            if libc::poll(&mut fd, 1, ms) != 1 || fd.revents & libc::POLLIN == 0 {
                if fd.revents & (libc::POLLHUP | libc::POLLNVAL) != 0 {
                    thread::sleep(wait);
                }
                return false;
            }
            let mut buf = [0u8; 64];
            libc::read(0, buf.as_mut_ptr().cast(), buf.len()) > 0
        }
    }

    /// Drops the keys typed while no key was awaited, so the next process does not get them.
    fn discard() {
        // SAFETY: tcflush(3) on this process's stdin.
        unsafe { libc::tcflush(0, libc::TCIFLUSH) };
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        if let Some(saved) = self.0 {
            // SAFETY: restores the attributes read in `enter` on the same descriptor.
            unsafe { libc::tcsetattr(0, libc::TCSANOW, &saved) };
        }
    }
}

#[cfg(test)]
mod tests {
    use rexomp_domain::state::PaneKind;
    use rexomp_store::paths::StateDir;

    use super::{AfterExit, Host, Native, PaneFiles, PaneSpec};

    #[test]
    fn agents_wait_for_a_handoff_services_show_their_exit_others_close() {
        assert!(matches!(
            Host::after_exit(PaneKind::Agent, 0, false),
            AfterExit::Linger {
                ms: 15_000,
                handoff: true,
                any_key: false,
                ..
            }
        ));
        let AfterExit::Linger {
            any_key, banner, ..
        } = Host::after_exit(PaneKind::Service, 130, false)
        else {
            panic!("a service shows its exit");
        };
        assert!(any_key && banner.unwrap().contains("exited (130)"));
        for code in [129, 143] {
            assert_eq!(
                Host::after_exit(PaneKind::Service, code, false),
                AfterExit::Close
            );
        }
        assert_eq!(Host::after_exit(PaneKind::Agent, 0, true), AfterExit::Close);
        assert_eq!(Host::after_exit(PaneKind::Init, 1, false), AfterExit::Close);
    }

    #[test]
    fn a_native_subagent_is_listed_until_it_ended_and_its_panel_closed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path());
        dir.create().unwrap();
        let native = |key: &str, anchor: &str, started_at| Native {
            key: key.to_owned(),
            anchor: anchor.to_owned(),
            name: key.to_owned(),
            harness: None,
            agent_type: None,
            transcript: "/t.jsonl".into(),
            started_at,
            ended_at: None,
        };
        let natives = [
            native("b", "block:a", 2),
            native("a", "block:a", 1),
            native("c", "block:b", 3),
        ];
        natives
            .iter()
            .for_each(|native| PaneFiles::put_native(&dir, native).unwrap());
        PaneFiles::mark_done(&dir, "a").unwrap();
        PaneFiles::mark_done(&dir, "c").unwrap();
        let listed = PaneFiles::natives(&dir, "block:a");
        let ended: Vec<(&str, bool)> = listed
            .iter()
            .map(|native| (native.key.as_str(), native.ended_at.is_some()))
            .collect();
        assert_eq!(ended, [("a", true), ("b", false)]);
        let now = listed[0].ended_at.unwrap();
        PaneFiles::forget_natives(&dir, "block:a", now);
        assert_eq!(PaneFiles::natives(&dir, "block:a"), [natives[0].clone()]);
        assert!(!PaneFiles::done(&dir, "a"));
        assert_eq!(PaneFiles::natives(&dir, "block:b").len(), 1);
        // The same key at work again.
        PaneFiles::put_native(&dir, &natives[2]).unwrap();
        assert!(!PaneFiles::done(&dir, "c"));
        assert_eq!(PaneFiles::native(&dir, "c").unwrap().ended_at, None);
    }

    #[test]
    fn a_spec_runs_once_and_done_marks_are_per_key() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path());
        dir.create().unwrap();
        let spec = PaneSpec {
            anchor: "block:a".to_owned(),
            kind: PaneKind::Agent,
            label: "Explore".to_owned(),
            key: Some("01ab/cd".to_owned()),
            rows: None,
            argv: vec!["true".to_owned()],
            cwd: "/".into(),
        };
        PaneFiles::put(&dir, "block:p1", &spec).unwrap();
        assert_eq!(PaneFiles::take(&dir, "block:p1"), Some(spec));
        assert_eq!(PaneFiles::take(&dir, "block:p1"), None);
        PaneFiles::mark_done(&dir, "01ab/cd").unwrap();
        assert!(PaneFiles::done(&dir, "01ab/cd") && !PaneFiles::done(&dir, "01ab"));
        PaneFiles::clear_done(&dir, "01ab/cd");
        assert!(!PaneFiles::done(&dir, "01ab/cd"));
    }
}
