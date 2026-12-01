//! Subprocesses of rexomp-next (architecture §11, §12.1): deadlines, process groups and detached
//! spawn.

pub mod cmd;

pub use cmd::{Cmd, ExecError, Output, Runner, System};

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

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

    pub fn terminate(pid: u32) -> io::Result<()> {
        let pid = libc::pid_t::try_from(pid).map_err(io::Error::other)?;
        // SAFETY: plain kill(2) on a pid we were given; no memory is shared.
        if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

pub struct Detached;

impl Detached {
    /// Starts `program` in its own session with stdin closed and stdout and stderr appended to
    /// `log`, and returns its pid without waiting for it.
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
        let out = Self::log(log)?;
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
        // SAFETY: setsid is async-signal-safe and touches no memory of the parent.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        // The child is reparented to init when this short-lived client exits; never waited on.
        Ok(command.spawn()?.id())
    }

    fn log(path: &Path) -> io::Result<File> {
        OpenOptions::new()
            .create(true)
            .append(true)
            .mode(0o600)
            .open(path)
    }
}

#[cfg(test)]
mod tests {
    use super::Process;

    #[test]
    fn this_process_is_alive_and_a_huge_pid_is_not() {
        assert!(Process::alive(std::process::id()));
        assert!(!Process::alive(u32::MAX));
    }
}
