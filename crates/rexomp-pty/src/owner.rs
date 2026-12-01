//! Waiting for another process's exit without polling (§15.2): kqueue `NOTE_EXIT` on macOS and
//! the BSDs, a pidfd on Linux.

/// Returns once `pid` has exited, or at once when it is already gone.
#[cfg(target_os = "linux")]
pub fn wait_exit(pid: u32) {
    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::process::{Pid, PidfdFlags, pidfd_open};

    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    let Ok(fd) = pidfd_open(pid, PidfdFlags::empty()) else {
        return;
    };
    loop {
        let mut fds = [PollFd::new(&fd, PollFlags::IN)];
        match poll(&mut fds, None) {
            Err(rustix::io::Errno::INTR) => continue,
            _ => return,
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn wait_exit(pid: u32) {
    use rustix::buffer::spare_capacity;
    use rustix::event::kqueue::{Event, EventFilter, EventFlags, ProcessEvents, kevent, kqueue};
    use rustix::process::Pid;

    let Some(pid) = i32::try_from(pid).ok().and_then(Pid::from_raw) else {
        return;
    };
    let Ok(queue) = kqueue() else {
        return;
    };
    let watch = Event::new(
        EventFilter::Proc {
            pid,
            flags: ProcessEvents::EXIT,
        },
        EventFlags::ADD | EventFlags::ONESHOT,
        std::ptr::null_mut(),
    );
    let mut changes = vec![watch];
    loop {
        let mut events = Vec::with_capacity(1);
        // SAFETY: the change list names a process, not a file descriptor.
        match unsafe { kevent(&queue, &changes, spare_capacity(&mut events), None) } {
            Err(rustix::io::Errno::INTR) => changes.clear(),
            // ESRCH: already gone.
            Err(_) => return,
            Ok(_) if events.is_empty() => changes.clear(),
            Ok(_) => return,
        }
    }
}
