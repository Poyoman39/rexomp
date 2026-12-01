use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rexomp_domain::ports::{PortError, Rex, Side, Terminal};
use rexomp_exec::{Cmd, ExecError, Output, Runner};

use super::RexCli;

/// Plays back answers in order and records the command lines.
struct Scripted {
    answers: Mutex<VecDeque<Output>>,
    seen: Mutex<Vec<String>>,
}

impl Runner for Scripted {
    fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
        self.seen.lock().unwrap().push(cmd.to_string());
        Ok(self.answers.lock().unwrap().pop_front().unwrap())
    }
}

fn ok(stdout: &str) -> Output {
    Output {
        code: 0,
        stdout: stdout.to_owned(),
        stderr: String::new(),
    }
}

fn failed(stderr: &str) -> Output {
    Output {
        code: 1,
        stdout: String::new(),
        stderr: stderr.to_owned(),
    }
}

fn rex(answers: Vec<Output>) -> (RexCli, Arc<Scripted>) {
    let runner = Arc::new(Scripted {
        answers: Mutex::new(answers.into()),
        seen: Mutex::new(Vec::new()),
    });
    let cli = RexCli::with_runner(runner.clone(), RexCli::DEADLINE, Duration::ZERO);
    (cli, runner)
}

const PLACE: &str = r#"{"session_id": "session:s1", "block": {"block_id": "block:b1",
    "label": "[Demo] master", "placement": "placed", "window_id": "window:w1", "owner": "client:c1"},
    "api": {"events": {}}}"#;

const SESSION: &str = r#"{"revision": 7, "session_id": "session:s1", "label": "demo",
    "active_window_id": "window:w1", "windows": [{"window_id": "window:w1", "label": "Main",
    "focused_block_id": "block:b1", "layers": [{"layer_id": "layer:l1", "kind": "tiled",
    "blocks": [{"block_id": "block:b1", "label": "master"}, {"block_id": "block:b2", "label": "x"}]}]}]}"#;

const CLIENTS: &str = r#"{"clients": [
    {"client_id": "client:cli", "principal": {"kind": "peer"}, "connection_state": "connected"},
    {"client_id": "client:app", "info": {"kind": "app", "platform": "macos", "name": "Rex",
     "label": "Laptop"}, "connection_state": "connected"}]}"#;

fn terminal(argv: &[&str]) -> Terminal {
    Terminal {
        label: "[Feat] Add export".to_owned(),
        cwd: PathBuf::from("/wt/x"),
        argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
        focus: false,
    }
}

#[test]
fn reads_where_a_block_lives_its_session_and_the_apps() {
    let (cli, _) = rex(vec![ok(PLACE), ok(SESSION), ok(CLIENTS)]);
    let place = cli.block_inspect("block:b1").unwrap();
    assert_eq!(place.session_id, "session:s1");
    assert_eq!(place.block.window_id, "window:w1");
    let session = cli.session_inspect("session:s1").unwrap();
    assert_eq!(session.windows[0].blocks, ["block:b1", "block:b2"]);
    assert_eq!(session.active_window_id.as_deref(), Some("window:w1"));
    let apps = cli.apps().unwrap();
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].client_id, "client:app");
}

#[test]
fn creates_windows_and_splits_with_the_terminal_after_a_separator() {
    let created = r#"{"block_ids": ["block:n1"], "revision": 9, "window_id": "window:n"}"#;
    let (cli, runner) = rex(vec![ok(created), ok(created)]);
    let window = cli
        .window_new("session:s1", &terminal(&["rexomp", "_run", "worker", "x"]))
        .unwrap();
    assert_eq!(window.window_id.as_deref(), Some("window:n"));
    let block = cli
        .split("block:b1", Side::Right, 40, &terminal(&[]))
        .unwrap();
    assert_eq!(block, "block:n1");
    let seen = runner.seen.lock().unwrap();
    assert_eq!(
        seen[0],
        "rex --timeout 3000ms window new -s session:s1 [Feat] Add export -c /wt/x --focus=false \
         --json -- rexomp _run worker x"
    );
    assert_eq!(
        seen[1],
        "rex --timeout 3000ms split -b block:b1 --split right --ratio 40 --label [Feat] Add export \
         -c /wt/x --focus=false --json"
    );
}

#[test]
fn retries_once_while_rex_replaces_itself() {
    let (cli, runner) = rex(vec![failed("rex: cannot execute binary"), ok("")]);
    cli.block_close("block:b2").unwrap();
    assert_eq!(runner.seen.lock().unwrap().len(), 2);

    let (cli, runner) = rex(vec![failed("no such block")]);
    let error = cli.block_rename("block:zz", "x").unwrap_err();
    assert!(matches!(error, PortError::Failed { .. }));
    assert_eq!(runner.seen.lock().unwrap().len(), 1);
}

#[test]
fn selects_a_session_window_in_an_app() {
    let (cli, runner) = rex(vec![ok("")]);
    cli.select("client:app", "session:s1", "window:w1").unwrap();
    assert_eq!(
        runner.seen.lock().unwrap()[0],
        "rex --timeout 3000ms -C client:app do session.select session_id=session:s1 window_id=window:w1"
    );
}

#[test]
fn unexpected_output_is_a_parse_error() {
    let (cli, _) = rex(vec![ok("not json")]);
    assert!(matches!(
        cli.block_ls("session:s1"),
        Err(PortError::Parse { .. })
    ));
}

/// Opt-in: `cargo test -p rexomp-rex -- --ignored` inside a Rex pane. Read-only.
#[test]
#[ignore = "needs a running Rex and REX_BLOCK"]
fn the_real_rex_knows_this_pane() {
    let block = std::env::var("REX_BLOCK").unwrap();
    let cli = RexCli::new(RexCli::DEADLINE);
    let place = cli.block_inspect(&block).unwrap();
    assert_eq!(place.block.block_id, block);
    let session = cli.session_inspect(&place.session_id).unwrap();
    assert!(session.windows.iter().any(|w| w.blocks.contains(&block)));
}
