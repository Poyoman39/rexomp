//! Which agent and model a master, `ask` and `spawn` start, on the real binary with stub programs on its PATH.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::json;
use tempfile::TempDir;

/// `rex`, `git` and an agent that log their calls.
const STUBS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stubs");

struct Project {
    tmp: TempDir,
}

impl Project {
    /// A repository with these agents installed.
    fn new(config: &str, agents: &[&str]) -> Project {
        let project = Project {
            tmp: tempfile::tempdir().unwrap(),
        };
        fs::create_dir_all(project.path("demo/.git")).unwrap();
        fs::create_dir_all(project.path("config/rexomp")).unwrap();
        fs::create_dir_all(project.path("bin")).unwrap();
        fs::create_dir_all(project.path("state/tmp")).unwrap();
        fs::write(project.path("config/rexomp/config.toml"), config).unwrap();
        fs::write(project.path("brief.md"), "# Brief\n").unwrap();
        agents.iter().for_each(|agent| {
            symlink(format!("{STUBS}/agent"), project.path("bin").join(agent)).unwrap();
        });
        project
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    /// Runs `rexomp` from the master's pane.
    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_rexomp"))
            .args(args)
            .current_dir(self.path("demo"))
            .env_clear()
            .env("PATH", format!("{}:{STUBS}", self.path("bin").display()))
            .env("CALLS", self.path("calls"))
            .env("HOME", self.tmp.path())
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("REXOMP_STATE", self.path("state"))
            // The core `spawn` starts afterwards is not under test.
            .env("REXOMP_BIN", "/usr/bin/true")
            .env("REXOMP_ROLE", "master")
            .env("REX_BLOCK", "b")
            .envs(env.iter().copied())
            .output()
            .unwrap()
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.path("calls")).unwrap_or_default()
    }

    /// The end of the command line of the tab `args` opens.
    fn launched(&self, args: &[&str]) -> String {
        let output = self.run(args, &[]);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{errors}");
        let calls = self.calls();
        let line = calls
            .lines()
            .rfind(|line| line.contains("_run-agent"))
            .unwrap();
        line.split_once(".md").unwrap().1.trim().to_owned()
    }

    fn refused(&self, args: &[&str]) -> String {
        let output = self.run(args, &[]);
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(self.calls(), "");
        assert!(!self.path("state/asks").exists());
        let intents = fs::read_dir(self.path("state/intents"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().is_file())
            .count();
        assert_eq!(intents, 0);
        String::from_utf8(output.stderr).unwrap()
    }
}

const ASK: &str = "[ask]\nenabled = true\n";

#[test]
fn an_ask_runs_its_own_agent_and_the_flag_beats_the_key() {
    let config = format!("{ASK}[agent]\nkind = \"omp\"\nask = \"agy\"\n");
    let project = Project::new(&config, &["omp", "agy", "claude"]);
    assert_eq!(project.launched(&["ask", "--", "why"]), "--agent agy");
    assert_eq!(
        project.launched(&["ask", "--agent", "claude", "--", "why"]),
        "--agent claude"
    );
}

#[test]
fn without_a_key_the_ask_command_is_unchanged() {
    let project = Project::new(ASK, &["omp"]);
    assert_eq!(project.launched(&["ask", "--", "why"]), "");
}

#[test]
fn an_agent_not_installed_is_refused_before_anything_is_created() {
    let config = "ask.enabled = true\nagent.ask = \"agy\"\n";
    let project = Project::new(config, &["omp"]);
    let ask = project.refused(&["ask", "--", "why"]);
    assert!(
        ask.contains("agy is not installed (chosen by `agent.ask`)"),
        "{ask}"
    );
    let brief = project.path("brief.md").display().to_string();
    let spawn = project.refused(&["spawn", "x", "--brief", &brief, "--agent", "agy"]);
    assert!(
        spawn.contains("agy is not installed (chosen by `--agent`)"),
        "{spawn}"
    );
    let hooked = project.run(&["ask", "--", "why"], &[("REXOMP_TEST_AGENT_CMD", "true")]);
    assert!(hooked.status.success());
}

#[test]
fn an_old_config_naming_the_command_agent_is_refused_with_the_fix() {
    let config = "agent.kind = \"command\"\n[agents.command]\nargv = [\"gemini\"]\n";
    let project = Project::new(config, &["omp", "claude"]);
    let brief = project.path("brief.md").display().to_string();
    [
        &["spawn", "x", "--brief", &brief][..],
        &["master"],
        &["resume"],
        &[],
    ]
    .into_iter()
    .for_each(|args| {
        let error = project.refused(args);
        assert!(
            error.contains("the `command` agent was removed in rexomp 1.60.0"),
            "{error}"
        );
        assert!(
            error.contains("`rexomp config set agent.kind <agent>`"),
            "{error}"
        );
    });
    assert_eq!(
        fs::read_to_string(project.path("config/rexomp/config.toml")).unwrap(),
        config
    );
    let set = project.run(&["config", "set", "agent.kind", "claude"], &[]);
    assert!(
        set.status.success(),
        "{}",
        String::from_utf8_lossy(&set.stderr)
    );
}

#[test]
fn a_master_or_tab_of_the_removed_agent_is_not_resumed_but_still_shown() {
    let project = Project::new("", &["omp"]);
    let session = project.path("session.jsonl");
    let line = r#"{"message":{"role":"assistant","model":"not-omp-s"}}"#;
    fs::write(&session, line).unwrap();
    let write = |name: &str, doc: serde_json::Value| {
        fs::write(project.path("state").join(name), doc.to_string()).unwrap();
    };
    write(
        "masters.json",
        json!({"schema": 2, "seq": 1, "masters": [{
            "id": "bm", "block": "bm", "rex_session": "s", "window": "w", "agent": "command",
            "session_file": session, "started_at": 1, "last_active_at": 1,
        }]}),
    );
    write(
        "rexomp-tabs.json",
        json!({"schema": 2, "seq": 1, "rexomp_tabs": [{
            "slug": "old", "type": "Fix", "title": "Old tab", "branch": "old", "base": "main",
            "worktree": project.path("demo"), "links": [], "created_at": 1,
            "location_policy": "auto", "prepared": false,
            "spawned_by": "01MAYTFX6YAASK48KPPXY9F4TP", "status": "active", "tab": "open",
            "block": "b1", "agent": "command", "session_file": session,
        }]}),
    );
    let resume = project.refused(&["resume"]);
    assert!(
        resume.contains("removed in rexomp 1.60.0, so the last master cannot be resumed"),
        "{resume}"
    );
    let size = ["--width", "120", "--height", "40"];
    let shown = project.run(&[&["dashboard", "render"][..], &size].concat(), &[]);
    let shown = String::from_utf8(shown.stdout).unwrap();
    assert!(shown.contains("Old tab"), "{shown}");
    assert!(!shown.contains("not-omp-s"), "{shown}");
}

/// No pane: outside Rex.
const OUTSIDE: &[(&str, &str)] = &[("REX_BLOCK", ""), ("REXOMP_ROLE", "")];

impl Project {
    /// The model the agent of a master started by `args` in this pane gets.
    fn master_model(&self, args: &[&str]) -> Option<String> {
        let output = self.run(args, &[]);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{errors}");
        let calls = self.calls();
        let line = calls
            .lines()
            .rfind(|line| line.starts_with("claude "))
            .unwrap();
        let model = line.split_once("--model ")?.1;
        Some(model.split(' ').next().unwrap().to_owned())
    }

    /// The command line of the new Rex session `args` opens from outside Rex.
    fn opened(&self, args: &[&str]) -> String {
        let output = self.run(args, OUTSIDE);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{errors}");
        let calls = self.calls();
        let line = calls
            .lines()
            .rfind(|line| line.contains(" new demo "))
            .unwrap();
        line.split_once("/usr/bin/true ").unwrap().1.to_owned()
    }
}

#[test]
fn a_master_s_flags_are_refused_with_another_command() {
    let project = Project::new("", &["omp"]);
    [
        &["--agent", "omp", "ls"][..],
        &["--model", "m", "resume"],
        &["--agent", "omp", "some-plugin", "run"],
        &["resume", "--agent", "omp"],
        &["--agent", "command"],
        &["master", "--agent", "command"],
    ]
    .into_iter()
    .for_each(|args| {
        assert_eq!(project.run(args, &[]).status.code(), Some(2), "{args:?}");
    });
    assert_eq!(project.calls(), "");
}

#[test]
fn outside_rex_the_new_session_gets_the_master_s_flags() {
    let config = "agent.kind = \"omp\"\nagent.master = \"claude\"\n";
    let project = Project::new(config, &["omp", "claude"]);
    let flags = ["--agent", "omp", "--model", "m"];
    assert_eq!(project.opened(&flags), "master --agent omp --model m");
    assert_eq!(project.opened(&[]), "master --agent claude");
    assert_eq!(
        project.opened(&["resume", "--model", "m"]),
        "resume --model m"
    );
    let plain = Project::new("", &["omp"]);
    assert_eq!(plain.opened(&[]), "master");
}

#[test]
fn a_master_s_agent_not_installed_is_refused_in_and_outside_rex() {
    let project = Project::new("", &["omp"]);
    [&["--agent", "agy"][..], &["master", "--agent", "agy"]]
        .into_iter()
        .for_each(|args| {
            let error = project.refused(args);
            assert!(error.contains("(chosen by `--agent`)"), "{error}");
        });
    let outside = project.run(&["--agent", "agy"], OUTSIDE);
    assert_eq!(outside.status.code(), Some(1));
    assert_eq!(project.calls(), "");
}

#[test]
fn a_resumed_master_keeps_the_agent_and_model_it_was_started_with() {
    let config = "agent.kind = \"omp\"\n[agents.claude.models]\nmaster = \"configured\"\n";
    let project = Project::new(config, &["omp", "claude"]);
    let model = |args: &[&str]| project.master_model(args);
    // What the agent's own hook reports once its session exists.
    let session = project.path("session.jsonl").display().to_string();
    fs::write(&session, "{}").unwrap();
    let report = || {
        let params = json!({"id": "b", "block": "b", "pid": 1, "session_file": session});
        let output = project.run(&["_ext", "master.register", &params.to_string()], &[]);
        assert!(output.status.success());
    };
    let asked = Some("asked".to_owned());
    assert_eq!(model(&["--agent", "claude", "--model", "asked"]), asked);
    report();
    assert_eq!(model(&["resume"]), asked);
    assert!(project.calls().contains("--resume session"));
    let other = Some("other".to_owned());
    assert_eq!(model(&["resume", "--model", "other"]), other);
    assert_eq!(model(&["resume"]), other);
    // For that master only.
    assert_eq!(
        model(&["master", "--agent", "claude"]),
        Some("configured".to_owned())
    );
    report();
    assert_eq!(model(&["resume"]), Some("configured".to_owned()));
}
