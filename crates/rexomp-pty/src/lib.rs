//! pty runner of rexomp (architecture §15.2), replacing `script -F`, the perl shim and the
//! `stty` loop: the child leads its own session on a fresh pty, with SIGINT and SIGQUIT back at
//! their defaults; keys, Ctrl-C and resizes pass through; output is teed to a log; the child is
//! hung up when the pane closes, its owner dies or its state dir disappears.

pub mod escalation;
mod owner;
pub mod tty;

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::{FdFlags, fcntl_setfd};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{
    OptionalActions, Termios, isatty, tcgetattr, tcgetwinsize, tcsetattr, tcsetwinsize,
};
use signal_hook::consts::{SIGHUP, SIGINT, SIGQUIT, SIGTERM, SIGUSR2, SIGWINCH};
use signal_hook::iterator::Signals;

use crate::escalation::Escalation;

/// What to run and where its side effects go.
pub struct Spec<'a> {
    pub argv: &'a [String],
    pub cwd: &'a Path,
    /// Added to the runner's own environment, which is the pane's (never omp's agent env).
    pub env: &'a [(String, String)],
    /// Raw output, appended.
    pub log: &'a Path,
    /// The process whose exit hangs the child up (`rexomp term`, Spec lesson 13).
    pub owner: Option<u32>,
    /// The state dir whose removal hangs the child up (Spec lesson 10).
    pub watch: Option<&'a Path>,
    /// Drive the pty from this process's terminal: raw mode, keys, size. Off, the child gets
    /// no input (tests, detached runs).
    pub interactive: bool,
    pub inject: Option<Receiver<Vec<u8>>>,
    pub activity: Option<Sender<Activity>>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Activity {
    Output(Vec<u8>),
    Key,
}

/// Why the run ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ending {
    Exited,
    /// SIGHUP, SIGTERM, SIGINT or SIGQUIT reached the runner: the pane is closing.
    PaneClosed,
    OwnerGone,
    DirGone,
    /// SIGUSR2: a graceful stop (`term.stop`).
    Stopped,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Outcome {
    pub code: i32,
    pub ending: Ending,
}

impl Outcome {
    /// The pane was closed, the owner died or the state dir vanished.
    pub const CLOSED: i32 = 129;
    /// Stopped on request.
    pub const STOPPED: i32 = 143;

    fn new(ending: Ending, status: ExitStatus) -> Outcome {
        let code = match ending {
            Ending::Exited => rexomp_exec::exit_code(status),
            Ending::Stopped => Self::STOPPED,
            Ending::PaneClosed | Ending::OwnerGone | Ending::DirGone => Self::CLOSED,
        };
        Outcome { code, ending }
    }
}

enum Event {
    Child(ExitStatus),
    Signal(i32),
    Owner,
    DirGone,
}

pub struct Pty;

impl Pty {
    /// How long output may still drain after the child exited.
    const DRAIN: Duration = Duration::from_millis(500);
    const DIR_CHECK: Duration = Duration::from_secs(1);

    /// Runs `spec` on a new pty and returns once the child is gone. `started` gets the child's
    /// pid, which is also its process group.
    pub fn run(spec: Spec<'_>, started: impl FnOnce(u32)) -> io::Result<Outcome> {
        let Some((program, args)) = spec.argv.split_first() else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty command"));
        };
        let stdin = io::stdin();
        let outer = (spec.interactive && isatty(stdin.as_fd())).then(|| stdin.as_fd());
        let (master, slave) = Self::open()?;
        if let Some(outer) = outer
            && let Ok(size) = tcgetwinsize(outer)
        {
            tcsetwinsize(&master, size)?;
        }
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(spec.log)?;
        let signals = Signals::new([SIGWINCH, SIGHUP, SIGTERM, SIGINT, SIGQUIT, SIGUSR2])?;
        let _raw = outer.map(Raw::enter).transpose()?;

        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(spec.cwd)
            .envs(spec.env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        // SAFETY: only async-signal-safe libc calls run between fork and exec, on the child's own
        // descriptors and signal state.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                let mut all: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&mut all);
                libc::sigprocmask(libc::SIG_SETMASK, &all, std::ptr::null_mut());
                for signal in [
                    libc::SIGINT,
                    libc::SIGQUIT,
                    libc::SIGTSTP,
                    libc::SIGTTIN,
                    libc::SIGTTOU,
                    libc::SIGPIPE,
                    libc::SIGHUP,
                    libc::SIGCHLD,
                ] {
                    libc::signal(signal, libc::SIG_DFL);
                }
                Ok(())
            });
        }
        let mut child = command.spawn()?;
        drop(command);
        let pid = child.id();
        started(pid);

        let master = Arc::new(master);
        let (tx, rx) = mpsc::channel();
        let (wake, woken) = UnixStream::pair()?;
        let done = Arc::new(AtomicBool::new(false));
        let (drained_tx, drained) = mpsc::channel();
        Self::pump_output(
            File::from(master.try_clone()?),
            log,
            outer.is_some(),
            spec.activity.clone(),
            drained_tx,
        );
        if outer.is_some() || spec.inject.is_some() {
            let (keys, typed) = mpsc::channel();
            Self::pump_writes(File::from(master.try_clone()?), typed);
            if outer.is_some() {
                Self::pump_input(keys.clone(), spec.activity, woken);
            }
            if let Some(inject) = spec.inject {
                thread::spawn(move || {
                    inject.iter().try_for_each(|bytes| keys.send(bytes)).ok();
                });
            }
        }
        Self::forward_signals(signals, Arc::clone(&master), outer.is_some(), tx.clone());
        if let Some(owner) = spec.owner {
            let tx = tx.clone();
            thread::spawn(move || {
                owner::wait_exit(owner);
                let _ = tx.send(Event::Owner);
            });
        }
        if let Some(dir) = spec.watch {
            Self::watch_dir(dir.to_owned(), Arc::clone(&done), tx.clone());
        }
        let waiter = tx;
        thread::spawn(move || {
            if let Ok(status) = child.wait() {
                let _ = waiter.send(Event::Child(status));
            }
        });

        let mut ending = Ending::Exited;
        let mut escalation: Option<Escalation> = None;
        let status = loop {
            let event = match escalation.as_ref().and_then(Escalation::deadline) {
                Some(deadline) => {
                    match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                        Ok(event) => Some(event),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => break None,
                    }
                }
                None => match rx.recv() {
                    Ok(event) => Some(event),
                    Err(_) => break None,
                },
            };
            let (reason, steps): (Ending, &'static [(i32, Duration)]) = match event {
                Some(Event::Child(status)) => break Some(status),
                None => {
                    if let Some(signal) = escalation.as_mut().and_then(|e| e.due(Instant::now())) {
                        let _ = rexomp_exec::Process::signal_group(pid, signal);
                    }
                    continue;
                }
                Some(Event::Signal(SIGUSR2)) => (Ending::Stopped, &Escalation::STOP),
                Some(Event::Signal(_)) => (Ending::PaneClosed, &Escalation::CLOSE),
                Some(Event::Owner) => (Ending::OwnerGone, &Escalation::CLOSE),
                Some(Event::DirGone) => (Ending::DirGone, &Escalation::CLOSE),
            };
            if escalation.is_none() {
                ending = reason;
                let (started, signal) = Escalation::start(steps, Instant::now());
                let _ = rexomp_exec::Process::signal_group(pid, signal);
                escalation = Some(started);
            }
        };
        done.store(true, Ordering::Relaxed);
        let _ = (&wake).write_all(b"x");
        let _ = drained.recv_timeout(Self::DRAIN);
        let status = status.ok_or_else(|| io::Error::other("lost the child's exit status"))?;
        Ok(Outcome::new(ending, status))
    }

    fn open() -> io::Result<(OwnedFd, File)> {
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY)?;
        fcntl_setfd(&master, FdFlags::CLOEXEC)?;
        grantpt(&master)?;
        unlockpt(&master)?;
        let name = ptsname(&master, Vec::new())?;
        let path = Path::new(std::ffi::OsStr::from_bytes(name.as_bytes()));
        let slave = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NOCTTY)
            .open(path)?;
        Ok((master, slave))
    }

    /// pty → the pane and the log, raw. Ends at EOF or EIO, once every holder of the slave is gone.
    fn pump_output(
        mut master: File,
        mut log: File,
        echo: bool,
        activity: Option<Sender<Activity>>,
        drained: Sender<()>,
    ) {
        thread::spawn(move || {
            let mut buf = [0u8; 8192];
            let mut stdout = io::stdout();
            loop {
                match master.read(&mut buf) {
                    Ok(0) => break,
                    Ok(read) => {
                        if echo {
                            let _ = stdout.write_all(&buf[..read]);
                            let _ = stdout.flush();
                        }
                        let _ = log.write_all(&buf[..read]);
                        if let Some(activity) = &activity {
                            let _ = activity.send(Activity::Output(buf[..read].to_vec()));
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = drained.send(());
        });
    }

    fn pump_writes(mut master: File, chunks: Receiver<Vec<u8>>) {
        thread::spawn(move || {
            chunks
                .iter()
                .try_for_each(|chunk| master.write_all(&chunk))
                .ok();
        });
    }

    /// The pane's keys → the writer, byte for byte, until `woken` says the child is gone.
    fn pump_input(keys: Sender<Vec<u8>>, activity: Option<Sender<Activity>>, woken: UnixStream) {
        thread::spawn(move || {
            let stdin = io::stdin();
            let mut buf = [0u8; 4096];
            loop {
                let mut fds = [
                    PollFd::new(&stdin, PollFlags::IN),
                    PollFd::new(&woken, PollFlags::IN),
                ];
                match poll(&mut fds, None) {
                    Err(rustix::io::Errno::INTR) => continue,
                    Err(_) => return,
                    Ok(_) => {}
                }
                if !fds[1].revents().is_empty() {
                    return;
                }
                if fds[0].revents().is_empty() {
                    continue;
                }
                // Unbuffered: a buffered read could hold keys back that poll no longer reports.
                match rustix::io::read(stdin.as_fd(), &mut buf).map_err(io::Error::from) {
                    Ok(0) | Err(_) => return,
                    Ok(read) => {
                        if keys.send(buf[..read].to_vec()).is_err() {
                            return;
                        }
                        if let Some(activity) = &activity {
                            let _ = activity.send(Activity::Key);
                        }
                    }
                }
            }
        });
    }

    /// SIGWINCH copies the pane's size onto the pty, so the kernel signals the child's
    /// foreground group (Spec lesson 7); the others end the run.
    fn forward_signals(
        mut signals: Signals,
        master: Arc<OwnedFd>,
        resize: bool,
        tx: Sender<Event>,
    ) {
        thread::spawn(move || {
            for signal in signals.forever() {
                if signal == SIGWINCH {
                    if resize && let Ok(size) = tcgetwinsize(io::stdin().as_fd()) {
                        let _ = tcsetwinsize(&*master, size);
                    }
                } else if tx.send(Event::Signal(signal)).is_err() {
                    return;
                }
            }
        });
    }

    fn watch_dir(dir: std::path::PathBuf, done: Arc<AtomicBool>, tx: Sender<Event>) {
        thread::spawn(move || {
            while !done.load(Ordering::Relaxed) {
                thread::sleep(Self::DIR_CHECK);
                if !dir.is_dir() {
                    let _ = tx.send(Event::DirGone);
                    return;
                }
            }
        });
    }
}

/// The pane's tty in raw mode, restored on drop: keys reach the child's line discipline, so
/// Ctrl-C is the child's SIGINT and never the runner's.
struct Raw {
    fd: i32,
    saved: Termios,
}

impl Raw {
    fn enter(fd: BorrowedFd<'_>) -> io::Result<Raw> {
        let saved = tcgetattr(fd)?;
        let mut raw = saved.clone();
        raw.make_raw();
        tcsetattr(fd, OptionalActions::Now, &raw)?;
        Ok(Raw {
            fd: fd.as_raw_fd(),
            saved,
        })
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        // SAFETY: the pane's stdin outlives the runner; this only borrows its descriptor.
        let fd = unsafe { BorrowedFd::borrow_raw(self.fd) };
        let _ = tcsetattr(fd, OptionalActions::Now, &self.saved);
    }
}

/// Writes `code` to `path` atomically (a temporary file in the same dir, then a rename).
pub fn write_exit(path: &Path, code: i32) -> io::Result<()> {
    rexomp_exec::atomic::Atomic::write_mode(
        path.parent().unwrap_or(Path::new(".")),
        path,
        format!("{code}\n").as_bytes(),
        0o644,
    )
}
