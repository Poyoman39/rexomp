//! Which agent `ask` and `spawn` start, on the real binary with stub programs on its PATH.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::json;
use tempfile::TempDir;

/// `rex` and `git` that log their calls.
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
            let path = project.path("bin").join(agent);
            fs::write(&path, "").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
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
