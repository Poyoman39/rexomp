//! The runner on real processes; no sleeps, each case ends as soon as its child does.

use std::fs::{self, File, OpenOptions};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use rexomp_pty::{Activity, Ending, Outcome, Pty, Spec};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Winsize, tcsetwinsize};

fn spec<'a>(argv: &'a [String], dir: &'a Path, log: &'a Path) -> Spec<'a> {
    Spec {
        argv,
        cwd: dir,
        env: &[],
        log,
        owner: None,
        watch: None,
        interactive: false,
        inject: None,
        activity: None,
    }
}

#[test]
fn injected_bytes_reach_the_child_and_its_output_is_observed() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let argv = sh("read line; echo \"got $line\"");
    let (inject, injected) = mpsc::channel();
    let (activity, observed) = mpsc::channel();
    inject.send(b"hello\r".to_vec()).unwrap();
    let mut spec = spec(&argv, dir.path(), &log);
    spec.inject = Some(injected);
    spec.activity = Some(activity);
    assert_eq!(Pty::run(spec, |_| {}).unwrap().code, 0);
    let output: Vec<u8> = observed
        .try_iter()
        .flat_map(|event| match event {
            Activity::Output(bytes) => bytes,
            Activity::Key => Vec::new(),
        })
        .collect();
    assert!(String::from_utf8_lossy(&output).contains("got hello"));
}

fn sh(script: &str) -> Vec<String> {
    ["/bin/sh", "-c", script].map(str::to_owned).to_vec()
}

#[test]
fn the_child_gets_a_tty_and_default_sigint() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let argv = sh("[ -t 0 ] && [ -t 1 ] && echo tty; kill -INT $$");
    let mut pid = 0;
    let outcome = Pty::run(spec(&argv, dir.path(), &log), |child| pid = child).unwrap();
    assert!(pid > 0);
    assert_eq!(
        outcome,
        Outcome {
            code: 130,
            ending: Ending::Exited
        }
    );
    assert!(fs::read_to_string(&log).unwrap().contains("tty"));
}

#[test]
fn an_owner_already_gone_hangs_the_child_up_with_129() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let mut gone = Command::new("/usr/bin/true").spawn().unwrap();
    let owner = gone.id();
    gone.wait().unwrap();
    let argv = sh("exec sleep 30");
    let mut spec = spec(&argv, dir.path(), &log);
    spec.owner = Some(owner);
    let outcome = Pty::run(spec, |_| {}).unwrap();
    assert_eq!(
        outcome,
        Outcome {
            code: Outcome::CLOSED,
            ending: Ending::OwnerGone
        }
    );
}

fn size(rows: u16, cols: u16) -> Winsize {
    Winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    }
}

/// Run by `a_pane_resize_reaches_the_child` with a pty as its terminal, like `rexomp term`.
#[test]
#[ignore = "the pane host of a_pane_resize_reaches_the_child"]
fn pane_host_for_the_resize_test() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("log");
    let argv = sh("trap 'stty size; kill $!; exit 0' WINCH; echo ready; sleep 10 & wait $!");
    let mut spec = spec(&argv, dir.path(), &log);
    spec.interactive = true;
    assert_eq!(Pty::run(spec, |_| {}).unwrap().code, 0);
}

#[test]
fn a_pane_resize_reaches_the_child() {
    let pane = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap();
    grantpt(&pane).unwrap();
    unlockpt(&pane).unwrap();
    let name = ptsname(&pane, Vec::new()).unwrap();
    let tty = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(Path::new(std::ffi::OsStr::from_bytes(name.as_bytes())))
        .unwrap();
    tcsetwinsize(&pane, size(24, 80)).unwrap();
    let mut host = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "pane_host_for_the_resize_test",
            "--ignored",
            "-q",
        ])
        .stdin(Stdio::from(tty.try_clone().unwrap()))
        .stdout(Stdio::from(tty.try_clone().unwrap()))
        .stderr(Stdio::from(tty))
        .spawn()
        .unwrap();

    let (tx, rx) = mpsc::channel();
    let mut reader = File::from(pane.try_clone().unwrap());
    thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(read @ 1..) = reader.read(&mut buf) {
            if tx.send(buf[..read].to_vec()).is_err() {
                return;
            }
        }
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut seen = String::new();
    let mut wait_for = |text: &str| {
        while !seen.contains(text) {
            let left = deadline.saturating_duration_since(Instant::now());
            let chunk = rx
                .recv_timeout(left)
                .unwrap_or_else(|_| panic!("no {text:?} in {seen:?}"));
            seen.push_str(&String::from_utf8_lossy(&chunk));
        }
    };
    wait_for("ready");
    tcsetwinsize(&pane, size(33, 111)).unwrap();
    let pid = libc::pid_t::try_from(host.id()).unwrap();
    // SAFETY: kill(2) on our own child; no memory is shared.
    assert_eq!(unsafe { libc::kill(pid, libc::SIGWINCH) }, 0);
    wait_for("33 111");
    assert!(host.wait().unwrap().success());
}
