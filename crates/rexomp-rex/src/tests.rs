use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rexomp_domain::layout::{Dir, Node, Place};
use rexomp_domain::ports::{BlockSize, PortError, Rex, Side, Terminal};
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
        .window_new(
            "session:s1",
            &terminal(&["rexomp", "_run", "rexomp_tab", "x"]),
        )
        .unwrap();
    assert_eq!(window.window_id.as_deref(), Some("window:n"));
    let block = cli
        .split("session:s1", "block:b1", Side::Right, 40, &terminal(&[]))
        .unwrap();
    assert_eq!(block, "block:n1");
    let seen = runner.seen.lock().unwrap();
    assert_eq!(
        seen[0],
        "rex --timeout 3000ms --autostart=false window new -s session:s1 [Feat] Add export -c /wt/x --focus=false \
         --json -- rexomp _run rexomp_tab x"
    );
    assert_eq!(
        seen[1],
        "rex --timeout 3000ms --autostart=false split -s session:s1 -b block:b1 --split right --ratio 40 --label \
         [Feat] Add export -c /wt/x --focus=false --json"
    );
}

/// A `session.view` answer, trimmed from a real one: agent left, two blocks stacked right.
const VIEW: &str = r#"{"revision": 5, "session_id": "session:s1", "label": "demo",
  "windows": [{"window_id": "window:w1", "label": "Main", "layers": [{"layer_id": "layer:l1",
  "kind": "tiled", "bounds": [0, 0, 1, 1], "layout": {"rect": [0, 0, 1, 1], "split": {
  "split_id": "split:a", "direction": "horizontal", "ratio": 0.6,
  "before": {"rect": [0, 0, 0.6, 1], "block_id": "block:agent"},
  "after": {"rect": [0.6, 0, 0.4, 1], "split": {"split_id": "split:b", "direction": "vertical",
    "ratio": 0.5, "before": {"rect": [0.6, 0, 0.4, 0.5], "block_id": "block:r1"},
    "after": {"rect": [0.6, 0.5, 0.4, 0.5], "block_id": "block:r2"}}}}},
  "blocks": [{"block_id": "block:agent"}, {"block_id": "block:r1"}, {"block_id": "block:r2"}]},
  {"layer_id": "layer:f", "kind": "floating", "layout": null,
   "blocks": [{"block_id": "block:float"}]}]}]}"#;

#[test]
fn reads_the_session_view_and_drives_new_split_and_resize_through_the_api() {
    let created = r#"{"anchor_id": "split:b", "block_ids": ["block:n2"], "revision": 6}"#;
    let (cli, runner) = rex(vec![ok(VIEW), ok(created), ok("{}")]);
    let view = cli.session_view("session:s1").unwrap();
    assert_eq!(view.revision, 5);
    assert!(view.alive("block:float") && view.alive("block:r2"));
    let tree = view.tree_of("block:agent").unwrap();
    let blocks: Vec<&str> = tree.leaves().iter().map(|(b, _)| *b).collect();
    assert_eq!(blocks, ["block:agent", "block:r1", "block:r2"]);
    assert!(
        matches!(tree, Node::Split { dir: Dir::Horizontal, ratio, .. } if (ratio - 0.6).abs() < 1e-9)
    );
    assert_eq!(tree.rect("block:r2").unwrap().y, 0.5);

    let block = cli
        .new_split(
            "session:s1",
            "split:b",
            Dir::Horizontal,
            Place::Before,
            None,
            &terminal(&["rexomp", "_pane", "p1"]),
        )
        .unwrap();
    assert_eq!(block, "block:n2");
    cli.resize_pane("session:s1", "block:r1", "block:r2", Dir::Vertical, 0.5)
        .unwrap();
    let seen = runner.seen.lock().unwrap();
    assert!(seen[0].starts_with(
        "rex --timeout 3000ms --autostart=false api call -s session:s1 session.view "
    ));
    let payload = |line: &str| -> serde_json::Value {
        serde_json::from_str(&line[line.find('{').unwrap()..]).unwrap()
    };
    let split = payload(&seen[1]);
    assert_eq!(split["anchor_id"], "split:b");
    assert_eq!(split["side"], "before");
    assert_eq!(split["layout"]["block"]["options"]["command"][1], "_pane");
    assert!(split.get("ratio").is_none());
    let resize = payload(&seen[2]);
    assert_eq!(resize["direction"], "vertical");
    assert_eq!(resize["ratio"], 0.5);
}

#[test]
fn a_detached_block_takes_the_place_of_a_stand_in_to_become_a_tab() {
    let hidden = r#"{"session_id": "session:s1", "block": {"block_id": "block:n1",
        "label": "coder", "placement": "detached"}}"#;
    let window = r#"{"block_ids": ["block:cat"], "revision": 9, "window_id": "window:n"}"#;
    let (cli, runner) = rex(vec![
        ok(r#"{"block_id": "block:n1", "revision": 1}"#),
        ok(hidden),
        ok(window),
        failed("conflict"),
        ok(""),
    ]);
    let block = cli
        .block_new_detached(
            "session:s1",
            &PathBuf::from("/wt/x"),
            &["rexomp".to_owned(), "_sub".to_owned()],
            &[("A".to_owned(), "1".to_owned())],
            "coder",
        )
        .unwrap();
    assert_eq!(block, "block:n1");
    // Even when the move fails, the stand-in goes.
    assert!(cli.block_to_tab(&block).is_err());
    let seen = runner.seen.lock().unwrap();
    assert_eq!(
        seen[0],
        "rex --timeout 3000ms --autostart=false api call -s session:s1 session.new_block \
         {\"flavor\":\"com.superlogical.terminal.shell\",\"label\":\"coder\",\"options\":\
         {\"command\":[\"rexomp\",\"_sub\"],\"cwd\":\"/wt/x\",\"env\":{\"A\":\"1\"}},\
         \"session_id\":\"session:s1\"}"
    );
    assert_eq!(
        seen[3],
        "rex --timeout 3000ms --autostart=false api call -s session:s1 session.move_block \
         {\"anchor_block_id\":\"block:cat\",\"block_id\":\"block:n1\",\
         \"direction\":\"horizontal\",\"session_id\":\"session:s1\",\"side\":\"after\"}"
    );
    assert_eq!(
        seen[4],
        "rex --timeout 3000ms --autostart=false block close block:cat -s block:cat"
    );
}

#[test]
fn only_a_block_rex_does_not_find_is_gone() {
    let (cli, _) = rex(vec![
        failed(r#"Error: block target "block:b" not found: session scope: no open block"#),
        failed("Error: connection refused"),
        ok(PLACE),
    ]);
    let gone: Vec<bool> = (0..3).map(|_| cli.block_gone("block:b")).collect();
    assert_eq!(gone, [true, false, false]);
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
fn a_failed_submit_key_after_the_text_is_an_error() {
    let (cli, runner) = rex(vec![ok(""), failed("no such key")]);
    let error = cli
        .block_send("block:b1", "run tests", Some("Enter"))
        .unwrap_err();
    assert!(matches!(error, PortError::Failed { .. }));
    assert_eq!(
        *runner.seen.lock().unwrap(),
        [
            "rex --timeout 3000ms --autostart=false block send -b block:b1 run tests",
            "rex --timeout 3000ms --autostart=false block send-key -b block:b1 Enter",
        ]
    );
}

#[test]
fn selects_a_session_window_in_an_app() {
    let (cli, runner) = rex(vec![ok("")]);
    cli.select("client:app", "session:s1", "window:w1").unwrap();
    assert_eq!(
        runner.seen.lock().unwrap()[0],
        "rex --timeout 3000ms --autostart=false -C client:app do session.select session_id=session:s1 window_id=window:w1"
    );
}

#[test]
fn a_refused_action_means_remote_control_is_off() {
    let (cli, _) = rex(vec![failed(
        "Error: Rex.app is not accepting actions. Turn on Remote Control in its Settings under General.",
    )]);
    assert_eq!(
        cli.select("client:app", "session:s1", "window:w1"),
        Err(PortError::RemoteControlOff)
    );

    let (cli, _) = rex(vec![failed("no such window")]);
    assert!(matches!(
        cli.select("client:app", "session:s1", "window:zz"),
        Err(PortError::Failed { .. })
    ));
}

#[test]
fn reads_a_block_size_in_cells() {
    let size = r#"{"columns":104,"rows":73,"cell_width_px":14,"cell_height_px":28,
      "owner":"client:c1","desired":[{"client_id":"client:c1","columns":104,"rows":73}]}"#;
    let (cli, runner) = rex(vec![ok(size)]);
    assert_eq!(
        cli.block_size("block:b1").unwrap(),
        BlockSize {
            columns: 104,
            rows: 73,
        }
    );
    assert_eq!(
        runner.seen.lock().unwrap()[0],
        "rex --timeout 3000ms --autostart=false block call -b block:b1 size"
    );
}

#[test]
fn a_config_loaded_with_errors_is_reloaded_and_one_not_read_is_not() {
    let answer = |stdout: &str, code| Output {
        code,
        stdout: stdout.to_owned(),
        stderr: "Error: the configuration has errors".to_owned(),
    };
    let (cli, _) = rex(vec![
        answer(
            r#"{"generation": 3, "diagnostics": [{"severity": "error"}]}"#,
            1,
        ),
        answer("", 4),
    ]);
    assert_eq!(cli.config_reload(), Ok(()));
    assert!(matches!(
        cli.config_reload(),
        Err(PortError::Failed { code: 4, .. })
    ));
}

#[test]
fn reads_the_program_in_the_foreground_of_a_block() {
    let process = r#"{"last_exit":null,"child":{"pid":1,"name":"login"},
        "foreground":{"pid":2,"name":"zsh","argv0":"-zsh"},"home":"/h"}"#;
    let (cli, _) = rex(vec![ok(process), ok(r#"{"foreground":null}"#)]);
    assert_eq!(cli.block_foreground("block:b1").unwrap(), "zsh");
    assert!(cli.block_foreground("block:b1").is_err());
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
