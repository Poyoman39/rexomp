//! Subprocesses of rexomp (architecture §11, §12.1): deadlines, process groups and detached
//! spawn.

pub mod atomic;
pub mod cmd;

pub use cmd::{Cmd, ExecError, Output, Runner, System};

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};

/// The exit code, or 128 + the signal that ended it.
pub fn exit_code(status: ExitStatus) -> i32 {
    status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .unwrap_or(-1)
}

pub fn is_executable(file: &Path) -> bool {
    file.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

pub fn find_in_path(program: &str, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(program))
        .find(|file| is_executable(file))
}

pub fn find_on_path(program: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|path| find_in_path(program, &path))
}

pub fn open_capped_log(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    if file.metadata()?.len() > Detached::LOG_MAX {
        file.set_len(0)?;
    }
    Ok(file)
}

pub struct Process;

impl Process {
    /// Whether `pid` names a live process (zombies included).
    pub fn alive(pid: u32) -> bool {
        let Ok(pid) = libc::pid_t::try_from(pid) else {
            return false;
        };
        // SAFETY: signal 0 only checks that the pid exists and may be signaled.
        let result = unsafe { libc::kill(pid, 0) };
        result == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }

    /// When the user's process `pid` started, as the kernel recorded it: with the pid, it tells a
    /// process from a later one that got the same number. Only good to compare with another one of
    /// the same system: µs since the epoch on macOS, clock ticks since boot on Linux, which a
    /// change of the date does not move. `None` when it ended, or is another user's.
    #[cfg(target_os = "macos")]
    pub fn started(pid: u32) -> Option<u64> {
        let pid = libc::c_int::try_from(pid).ok()?;
        let size = libc::c_int::try_from(size_of::<libc::proc_bsdinfo>()).ok()?;
        // SAFETY: the kernel fills at most `size` bytes of a struct we own, which is plain data.
        let info = unsafe {
            let mut info: libc::proc_bsdinfo = std::mem::zeroed();
            let into = (&raw mut info).cast();
            let filled = libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, into, size);
            (filled == size).then_some(info)?
        };
        Some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
    }

    #[cfg(not(target_os = "macos"))]
    pub fn started(pid: u32) -> Option<u64> {
        use std::os::unix::fs::MetadataExt;
        let dir = PathBuf::from(format!("/proc/{pid}"));
        // SAFETY: geteuid(2) only returns a number.
        let is_ours = dir.metadata().ok()?.uid() == unsafe { libc::geteuid() };
        let stat = std::fs::read_to_string(dir.join("stat")).ok()?;
        Self::ticks(&stat).filter(|_| is_ours)
    }

    /// `starttime` of a `/proc/<pid>/stat`, `None` for a zombie. The program's name comes before,
    /// in parentheses, and may hold spaces and parentheses.
    #[cfg(any(test, not(target_os = "macos")))]
    fn ticks(stat: &str) -> Option<u64> {
        let mut fields = stat.rsplit_once(')')?.1.split_ascii_whitespace();
        fields.next().filter(|state| *state != "Z")?;
        fields.nth(18)?.parse().ok()
    }

    /// Whether `pid` still names the process that had it and [`Self::started`] then; by its number
    /// alone when that was not recorded.
    pub fn runs(pid: u32, started: Option<u64>) -> bool {
        Self::started(pid).is_some_and(|now| started.is_none_or(|then| then == now))
    }

    /// Whether any process of group `pgid` is alive.
    pub fn group_alive(pgid: u32) -> bool {
        let Ok(pgid) = libc::pid_t::try_from(pgid) else {
            return false;
        };
        // SAFETY: signal 0 to a process group only checks it exists.
        let result = unsafe { libc::kill(-pgid, 0) };
        result == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }

    /// Sends `signal` (`libc::SIGINT`, …) to every process of group `pgid`.
    pub fn signal_group(pgid: u32, signal: i32) -> io::Result<()> {
        let pgid = libc::pid_t::try_from(pgid).map_err(io::Error::other)?;
        // SAFETY: plain kill(2) on a process group we were given; no memory is shared.
        if unsafe { libc::kill(-pgid, signal) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    /// Sends `signal` to the process `pid`.
    pub fn signal(pid: u32, signal: i32) -> io::Result<()> {
        let pid = libc::pid_t::try_from(pid).map_err(io::Error::other)?;
        // SAFETY: plain kill(2) on a pid we were given; no memory is shared.
        if unsafe { libc::kill(pid, signal) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

/// A child that owns the terminal while it runs, as a shell's foreground job: Ctrl-C reaches it
/// and not its parent, and its whole process group can be signalled.
pub struct Foreground;

impl Foreground {
    /// Spawns `command` in a new process group, given the terminal when stdin is one, with SIGINT
    /// and SIGQUIT back at their defaults (a parent may have ignored them).
    pub fn spawn(command: &mut Command) -> io::Result<std::process::Child> {
        // SAFETY: only async-signal-safe calls (setpgid, isatty, signal, tcsetpgrp, getpid) run
        // between fork and exec, and they touch no memory of the parent.
        unsafe {
            command.pre_exec(|| {
                if libc::setpgid(0, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                if libc::isatty(0) == 1 {
                    libc::signal(libc::SIGTTOU, libc::SIG_IGN);
                    libc::tcsetpgrp(0, libc::getpid());
                    libc::signal(libc::SIGTTOU, libc::SIG_DFL);
                }
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                libc::signal(libc::SIGQUIT, libc::SIG_DFL);
                Ok(())
            });
        }
        command.spawn()
    }

    /// Takes the terminal back for this process's group once the child is done.
    pub fn reclaim() {
        // SAFETY: plain libc calls on this process's own terminal and signal disposition.
        unsafe {
            if libc::isatty(0) == 1 {
                let previous = libc::signal(libc::SIGTTOU, libc::SIG_IGN);
                libc::tcsetpgrp(0, libc::getpgrp());
                libc::signal(libc::SIGTTOU, previous);
            }
        }
    }
}

pub struct Attached;

impl Attached {
    /// Runs `command` on this process's terminal, leaving Ctrl-C to it; `started` gets its pid.
    pub fn status(
        command: &mut Command,
        started: impl FnOnce(u32),
    ) -> io::Result<std::process::ExitStatus> {
        let mut child = command.spawn()?;
        // SAFETY: plain signal(2) calls on this process's own dispositions.
        let (int, quit) = unsafe {
            (
                libc::signal(libc::SIGINT, libc::SIG_IGN),
                libc::signal(libc::SIGQUIT, libc::SIG_IGN),
            )
        };
        started(child.id());
        let status = child.wait();
        // SAFETY: restores the dispositions saved above.
        unsafe {
            libc::signal(libc::SIGINT, int);
            libc::signal(libc::SIGQUIT, quit);
        }
        status
    }
}

pub struct Detached;

impl Detached {
    /// A log is emptied before a new run appends to it once it grows past this size.
    pub const LOG_MAX: u64 = 256 * 1024;

    /// Starts `program` in its own session with stdin closed and stdout and stderr appended to
    /// `log` (emptied first past `LOG_MAX`), and returns its pid without waiting for it. It is
    /// forked twice, so init adopts it: a caller that then execs (the master becomes omp) would
    /// never reap it, and a zombie still answers `kill -0`.
    pub fn spawn<I, S>(
        program: &Path,
        args: I,
        envs: &[(&str, &OsStr)],
        cwd: &Path,
        log: &Path,
    ) -> io::Result<u32>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let out = open_capped_log(log)?;
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(out);
        for (key, value) in envs {
            command.env(key, value);
        }
        let mut fds = [0; 2];
        // SAFETY: pipe(2) writes two fds into the array we own.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } == -1 {
            return Err(io::Error::last_os_error());
        }
        let [read, write] = fds;
        // Both ends close on exec: the grandchild keeps neither.
        for fd in fds {
            // SAFETY: fcntl on fds we just created.
            unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
        }
        // SAFETY: only async-signal-safe calls between fork and exec: fork, write, _exit, setsid.
        unsafe {
            command.pre_exec(move || {
                match libc::fork() {
                    -1 => return Err(io::Error::last_os_error()),
                    0 => {}
                    pid => {
                        let bytes = pid.to_ne_bytes();
                        libc::write(write, bytes.as_ptr().cast(), bytes.len());
                        libc::_exit(0);
                    }
                }
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let spawned = command.spawn();
        // SAFETY: closing our copy of the write end; the read end is read below, then closed.
        unsafe { libc::close(write) };
        let result = spawned.and_then(|mut middle| {
            // The middle process exits as soon as it has forked.
            middle.wait()?;
            let mut bytes = [0u8; std::mem::size_of::<libc::pid_t>()];
            // SAFETY: reading into a buffer we own, from the pipe's read end.
            let n = unsafe { libc::read(read, bytes.as_mut_ptr().cast(), bytes.len()) };
            if n != bytes.len() as isize {
                return Err(io::Error::other("the detached process did not start"));
            }
            u32::try_from(libc::pid_t::from_ne_bytes(bytes)).map_err(io::Error::other)
        });
        // SAFETY: closing the read end we own.
        unsafe { libc::close(read) };
        result
    }
}

#[cfg(test)]
mod tests {
    use super::Process;

    #[test]
    fn a_detached_process_is_not_our_child() {
        let tmp = std::env::temp_dir().join(format!("rexomp-detached-{}", std::process::id()));
        let pid = super::Detached::spawn(
            std::path::Path::new("/bin/sleep"),
            ["0"],
            &[],
            std::path::Path::new("/"),
            &tmp,
        )
        .unwrap();
        // SAFETY: waitpid on a pid that is not our child fails with ECHILD.
        let status =
            unsafe { libc::waitpid(pid as libc::pid_t, std::ptr::null_mut(), libc::WNOHANG) };
        assert_eq!(status, -1, "the grandchild belongs to init, not to us");
        let _ = std::fs::remove_file(tmp);
    }

    #[test]
    fn a_log_past_the_limit_is_emptied_before_a_run_appends() {
        let dir = std::env::temp_dir().join(format!("rexomp-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let small = dir.join("small.log");
        let big = dir.join("big.log");
        std::fs::write(&small, "kept\n").unwrap();
        std::fs::write(&big, vec![b'x'; super::Detached::LOG_MAX as usize + 1]).unwrap();
        let mut log = super::open_capped_log(&small).unwrap();
        std::io::Write::write_all(&mut log, b"new\n").unwrap();
        assert_eq!(std::fs::read_to_string(&small).unwrap(), "kept\nnew\n");
        let mut log = super::open_capped_log(&big).unwrap();
        std::io::Write::write_all(&mut log, b"new\n").unwrap();
        assert_eq!(std::fs::read_to_string(&big).unwrap(), "new\n");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn this_process_is_alive_and_a_huge_pid_is_not() {
        assert!(Process::alive(std::process::id()));
        assert!(!Process::alive(u32::MAX));
    }

    #[test]
    fn a_process_is_told_from_another_one_with_its_number() {
        let me = std::process::id();
        let started = Process::started(me);
        assert!(started.is_some() && Process::started(me) == started);
        assert!(Process::runs(me, started) && Process::runs(me, None));
        assert!(!Process::runs(me, started.map(|at| at + 1)));
        assert!(!Process::runs(u32::MAX, None));
        // The first process is the system's: after a reboot, an agent's pid may name one of those.
        // SAFETY: geteuid(2) only returns a number.
        if unsafe { libc::geteuid() } != 0 {
            assert!(Process::alive(1) && !Process::runs(1, None));
        }
    }

    #[test]
    fn the_start_is_read_after_a_program_name_with_spaces_and_parentheses() {
        let stat = |state: &str| {
            format!("42 (a) (b c) {state} 1 42 42 0 -1 4194560 1 0 0 0 5 6 0 0 20 0 1 0 98765 1 2")
        };
        assert_eq!(Process::ticks(&stat("S")), Some(98765));
        assert_eq!(Process::ticks(&stat("Z")), None);
        assert_eq!(Process::ticks("42 (a"), None);
    }
}
