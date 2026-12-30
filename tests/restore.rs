//! What the panes that Rex brings back run (`_restore`, `_restore-pane`), on the real binary with
//! stub programs on its PATH. The pane is always block `b`.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::Command;

use serde_json::{Value, json};
use tempfile::TempDir;

const STUBS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stubs");

struct Project {
    tmp: TempDir,
}

impl Project {
    fn new() -> Project {
        let project = Project {
            tmp: tempfile::tempdir().unwrap(),
        };
        for dir in ["demo/.git", "config/rexomp", "bin", "state/tmp"] {
            fs::create_dir_all(project.path(dir)).unwrap();
        }
        symlink(format!("{STUBS}/agent"), project.path("bin/omp")).unwrap();
        for session in ["mine", "latest"] {
            fs::write(project.path(session), "{}").unwrap();
        }
        project
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    fn write(&self, name: &str, doc: &Value) {
        fs::write(self.path("state").join(name), doc.to_string()).unwrap();
    }

    fn tab(&self, block: &str, status: &str) {
        self.tab_in(block, status, "demo");
    }

    fn tab_in(&self, block: &str, status: &str, worktree: &str) {
        let tab = json!({
            "slug": "t", "type": "Fix", "title": "T", "branch": "", "base": "",
            "worktree": self.path(worktree), "created_at": 1, "in_place": worktree == "demo",
            "location_policy": "none", "status": status, "tab": "closed", "block": block,
            "agent": "omp", "model": "m1", "session_file": self.path("mine"),
        });
        let doc = json!({"schema": 2, "seq": 1, "rexomp_tabs": [tab]});
        self.write("rexomp-tabs.json", &doc);
    }

    fn master(&self, block: &str, session: &str, active: u64) -> Value {
        json!({
            "id": block, "block": block, "rex_session": "s", "window": "w", "agent": "omp",
            "session_file": self.path(session), "started_at": 1, "last_active_at": active,
        })
    }

    /// Two dashboard panes: one beside this pane, one beside another agent.
    fn panes(&self) {
        let pane = |id: &str, anchor: &str| {
            json!({
                "pane_id": id, "block": id, "anchor": anchor, "kind": "band", "label": "Work",
                "key": format!("band-{anchor}"), "state": "running", "created_at": 1,
            })
        };
        let panes = [pane("left", "b"), pane("other", "c")];
        self.write(
            "panes.json",
            &json!({"schema": 2, "seq": 1, "panes": panes}),
        );
    }

    /// A trigger agent in this pane, beside the master of block `m`.
    fn side_agent(&self, cwd: &str) {
        let pane = json!({
            "pane_id": "p", "block": "b", "anchor": "m", "kind": "ask", "label": "Trigger agent",
            "state": "running", "created_at": 1,
        });
        let agent = json!({
            "id": "r", "role": "trigger", "block": "b", "pane": pane, "cwd": self.path(cwd),
            "trigger": "prs", "agent": "omp", "model": "m1", "session_file": self.path("mine"),
            "process": {"pid": 1, "started": 1},
        });
        let doc = json!({"schema": 2, "seq": 1, "side_agents": [agent]});
        self.write("side-agents.json", &doc);
    }

    /// What `args` calls, what it says, and its exit code. Every pane shows a shell at its prompt.
    fn run(&self, args: &[&str]) -> (String, String, i32) {
        self.run_with(args, "")
    }

    /// The same, the agent running the shell command `on_agent` before it ends.
    fn run_with(&self, args: &[&str], on_agent: &str) -> (String, String, i32) {
        let _ = fs::remove_file(self.path("calls"));
        let output = Command::new(env!("CARGO_BIN_EXE_rexomp"))
            .args(args)
            .current_dir(self.path("demo"))
            .env_clear()
            .env(
                "PATH",
                format!("{}:{STUBS}:/bin:/usr/bin", self.path("bin").display()),
            )
            .env("CALLS", self.path("calls"))
            .env("HOME", self.tmp.path())
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("REXOMP_STATE", self.path("state"))
            .env("REXOMP_BIN", "/usr/bin/true")
            .env("REX_BLOCK", "b")
            .env("FOREGROUND", "zsh")
            .env("ON_AGENT", on_agent)
            .output()
            .unwrap();
        (
            fs::read_to_string(self.path("calls")).unwrap_or_default(),
            String::from_utf8(output.stderr).unwrap(),
            output.status.code().unwrap(),
        )
    }

    /// The arguments of each agent started.
    fn agents(calls: &str) -> Vec<&str> {
        let is_agent = |line: &&str| line.contains("--append-system-prompt");
        calls.lines().filter(is_agent).collect()
    }
}

#[test]
fn an_active_tab_resumes_its_session_as_it_was_started_and_closes_its_pane_when_quit() {
    let project = Project::new();
    project.tab("b", "active");
    project.panes();
    let (calls, errors, code) = project.run(&["_restore"]);
    assert_eq!(code, 0, "{errors}");
    let agents = Project::agents(&calls);
    let mine = project.path("mine").display().to_string();
    assert_eq!(agents.len(), 1, "{calls}");
    assert!(agents[0].contains(&format!("--resume {mine}")) && agents[0].contains("--model m1"));
    // What was beside it goes before it starts; its own pane once it is quit.
    let at = |text: &str| calls.lines().position(|line| line.contains(text));
    let started = at("--append-system-prompt");
    assert!(at("block close left").is_some_and(|closed| Some(closed) < started));
    assert!(at("block close b").is_some_and(|closed| Some(closed) > started));
    assert_eq!(at("block close other"), None);
}

#[test]
fn a_master_resumes_the_session_of_its_pane_not_the_latest() {
    let project = Project::new();
    let masters = [
        project.master("b", "mine", 1),
        project.master("c", "latest", 9),
    ];
    project.write(
        "masters.json",
        &json!({"schema": 2, "seq": 1, "masters": masters}),
    );
    let (calls, errors, code) = project.run(&["_restore"]);
    assert_eq!(code, 0, "{errors}");
    let agents = Project::agents(&calls);
    assert_eq!(agents.len(), 1, "{calls}");
    assert!(agents[0].ends_with(&format!("--resume {}", project.path("mine").display())));
}

#[test]
fn temporary_triggers_end_with_a_new_master_but_not_with_a_restored_one() {
    for (command, kept) in [("_restore", true), ("master", false)] {
        let project = Project::new();
        let masters = [project.master("b", "mine", 1)];
        project.write(
            "masters.json",
            &json!({"schema": 2, "seq": 1, "masters": masters}),
        );
        let temp = project.path("config/rexomp/triggers/projects/demo/temp");
        fs::create_dir_all(&temp).unwrap();
        let trigger = "source = \"builtin:github.pr_status\"\n";
        fs::write(temp.join("ci.toml"), trigger).unwrap();
        let (calls, errors, code) = project.run(&[command]);
        assert_eq!(code, 0, "{errors}");
        assert_eq!(Project::agents(&calls).len(), 1, "{calls}");
        assert_eq!(temp.join("ci.toml").exists(), kept, "{command}");
    }
}

#[test]
fn the_pane_of_a_wrapped_moved_or_unknown_tab_starts_no_agent_and_stays() {
    for (block, status) in [("b", "wrapped"), ("b", "wrapping"), ("moved", "active")] {
        let project = Project::new();
        project.tab(block, status);
        let (calls, errors, code) = project.run(&["_restore"]);
        assert_eq!((calls.as_str(), code), ("", 1), "{block} {status}");
        assert!(errors.contains("not restored"), "{errors}");
    }
    let (calls, _, code) = Project::new().run(&["_restore"]);
    assert_eq!((calls.as_str(), code), ("", 1));
}

#[test]
fn a_master_started_in_the_pane_a_tab_left_is_what_comes_back_there() {
    let project = Project::new();
    project.tab("b", "active");
    let masters = [project.master("b", "latest", 1)];
    project.write(
        "masters.json",
        &json!({"schema": 2, "seq": 1, "masters": masters}),
    );
    let (calls, errors, code) = project.run(&["_restore"]);
    assert_eq!(code, 0, "{errors}");
    let agents = Project::agents(&calls);
    assert_eq!(agents.len(), 1, "{calls}");
    assert!(agents[0].contains("prompts/master.md"), "{calls}");
    assert!(agents[0].ends_with(&format!("--resume {}", project.path("latest").display())));
}

#[test]
fn a_tab_whose_worktree_is_gone_says_so_and_how_to_finish_it() {
    let project = Project::new();
    project.tab_in("b", "active", "gone");
    let (calls, errors, code) = project.run(&["_restore"]);
    assert_eq!(code, 1);
    assert!(Project::agents(&calls).is_empty(), "{calls}");
    assert!(
        errors.contains("is gone") && errors.contains("wrap --slug t"),
        "{errors}"
    );
}

#[test]
fn a_master_resumed_by_hand_replaces_the_shells_left_beside_it() {
    let project = Project::new();
    project.panes();
    let masters = [
        project.master("b", "mine", 1),
        project.master("c", "latest", 9),
    ];
    project.write(
        "masters.json",
        &json!({"schema": 2, "seq": 1, "masters": masters}),
    );
    let (calls, errors, code) = project.run(&["resume"]);
    assert_eq!(code, 0, "{errors}");
    let agents = Project::agents(&calls);
    assert!(agents[0].ends_with(&format!("--resume {}", project.path("mine").display())));
    assert!(calls.contains("block close left") && !calls.contains("block close other"));
}

#[test]
fn a_pane_beside_an_agent_closes_itself_without_starting_a_rex_server() {
    let (calls, errors, code) = Project::new().run(&["_restore-pane"]);
    assert_eq!(code, 0, "{errors}");
    assert_eq!(
        calls,
        "rex --timeout 3000ms --autostart=false block close b -s b\n"
    );
}

/// What an agent of block `b` does when Rex stops it: it has told its session, and fails.
fn stopped_by_rex(project: &Project, role: &str) -> String {
    let report = json!({"block": "b", "role": role, "transcript": project.path("mine")});
    let rexomp = env!("CARGO_BIN_EXE_rexomp");
    format!("{rexomp} _ext agent.report '{report}'; exit 1")
}

#[test]
fn an_ask_or_dashboard_agent_comes_back_on_its_session_until_it_is_quit() {
    for role in ["ask", "dashboard"] {
        let project = Project::new();
        let request = project.path("request.md").display().to_string();
        fs::write(&request, "Make it smaller").unwrap();
        let tell = "echo \"ask=$REXOMP_ASK\" >> \"$CALLS\"";
        let start = ["_run-agent", role, &request, "--model", "m1"];
        let (calls, errors, _) = project.run_with(&start, &stopped_by_rex(&project, role));
        assert!(calls.contains("Make it smaller"), "{calls} {errors}");
        let (calls, errors, code) = project.run_with(&["_restore-pane"], tell);
        assert_eq!(code, 0, "{errors}");
        let agents = Project::agents(&calls);
        let mine = project.path("mine").display().to_string();
        assert_eq!(agents.len(), 1, "{calls}");
        assert!(
            agents[0].ends_with(&format!("--resume {mine}")) && agents[0].contains("--model m1")
        );
        assert!(agents[0].contains(&format!("prompts/{role}.md")), "{calls}");
        // The master finds the request of an ask that reports to it by this id.
        assert_eq!(calls.contains("ask=request"), role == "ask", "{calls}");
        assert!(calls.contains("block close b"), "{calls}");
        let (calls, _, _) = project.run(&["_restore-pane"]);
        assert!(Project::agents(&calls).is_empty(), "{calls}");
    }
}

#[test]
fn the_agent_a_new_master_opens_again_does_not_come_back() {
    let project = Project::new();
    let request = project.path("request.md").display().to_string();
    fs::write(&request, "Upgrade").unwrap();
    let start = ["_run-agent", "dashboard", &request, "--transient"];
    let (calls, _, _) = project.run_with(&start, &stopped_by_rex(&project, "dashboard"));
    assert_eq!(Project::agents(&calls).len(), 1, "{calls}");
    let (calls, _, _) = project.run(&["_restore-pane"]);
    assert!(Project::agents(&calls).is_empty(), "{calls}");
    assert!(calls.contains("block close b"), "{calls}");
}

#[test]
fn a_trigger_agent_comes_back_in_its_folder_by_itself_or_by_hand() {
    for command in ["_restore-pane", "resume"] {
        let project = Project::new();
        project.side_agent("bin");
        let tell = "echo \"in $PWD for $REXOMP_TRIGGER\" >> \"$CALLS\"";
        let (calls, errors, code) = project.run_with(&[command], tell);
        assert_eq!(code, 0, "{errors}");
        let agents = Project::agents(&calls);
        assert_eq!(agents.len(), 1, "{command}: {calls}");
        assert!(agents[0].contains("prompts/trigger.md") && agents[0].contains("--resume"));
        assert!(calls.contains("/bin for prs"), "{calls}");
    }
    let project = Project::new();
    project.side_agent("gone");
    let (calls, errors, code) = project.run(&["_restore-pane"]);
    assert_eq!((calls.as_str(), code), ("", 1));
    assert!(errors.contains("gone is gone"), "{errors}");
}

#[test]
fn a_master_leaves_the_pane_of_an_agent_that_comes_back_by_itself() {
    for command in ["_restore", "resume"] {
        let project = Project::new();
        let masters = [project.master("b", "mine", 1)];
        project.write(
            "masters.json",
            &json!({"schema": 2, "seq": 1, "masters": masters}),
        );
        project.panes();
        let agent = json!({
            "id": "r", "role": "trigger", "block": "left", "cwd": project.path("demo"),
            "agent": "omp", "process": {"pid": 1, "started": 1},
        });
        let doc = json!({"schema": 2, "seq": 1, "side_agents": [agent]});
        project.write("side-agents.json", &doc);
        let (calls, errors, code) = project.run(&[command]);
        assert_eq!(code, 0, "{errors}");
        // Once it is quit, everything beside it closes.
        let (before, _) = calls.split_once("--append-system-prompt").unwrap();
        assert!(!before.contains("block close left"), "{command}: {calls}");
    }
}
