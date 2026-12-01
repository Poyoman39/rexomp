//! The runner on real processes; no sleeps, each case ends as soon as its child does.

use std::fs;
use std::path::Path;
use std::process::Command;

use rexomp_pty::{Ending, Outcome, Pty, Spec};

fn spec<'a>(argv: &'a [String], dir: &'a Path, log: &'a Path) -> Spec<'a> {
    Spec {
        argv,
        cwd: dir,
        env: &[],
        log,
        owner: None,
        watch: None,
        interactive: false,
    }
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
    let outcome = Pty::run(&spec(&argv, dir.path(), &log), |child| pid = child).unwrap();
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
    let outcome = Pty::run(&spec, |_| {}).unwrap();
    assert_eq!(
        outcome,
        Outcome {
            code: Outcome::CLOSED,
            ending: Ending::OwnerGone
        }
    );
}
