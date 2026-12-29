//! The agent, model, effort, prompt and subagents a rexompTab or a master starts with, then is reopened
//! with, on the real binary with stub programs on its PATH.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::{Value, json};
use tempfile::TempDir;

/// `rex`, `git` and an agent that log their calls.
const STUBS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stubs");
/// What the panes run, in place of rexomp.
const BIN: &str = "/usr/bin/true ";
/// The pane of the parent rexompTab `p`.
const PARENT: &[(&str, &str)] = &[("REXOMP_ROLE", "rexomp_tab"), ("REXOMP_SLUG", "p")];
/// The block the `rex` stub gives every tab, once closed.
const CLOSED: &[(&str, &str)] = &[("GONE", "b2")];
const SESSION_HOOK: &str = "master.register";

const BASE: &str = "[spawn]\nworktree = false\n[agent]\nkind = \"claude\"\n";
const TAB: &str = "[agents.claude.models]\nrexomp_tab = \"tab-model\"\nmaster = \"master-model\"\n\
    [agents.claude.effort]\nrexomp_tab = \"low\"\nmaster = \"low\"\n";
const CHANGED: &str = "[agents.claude.models]\nrexomp_tab = \"new-model\"\nmaster = \"new-model\"\n\
    [agents.claude.effort]\nrexomp_tab = \"max\"\nmaster = \"max\"\n";
const CODER: &str = "[subagents.coder]\ndescription = \"Writes code\"\nagent = \"codex\"\n";

struct Project {
    tmp: TempDir,
}

impl Project {
    /// The active rexompTab `p`, omp and Claude Code installed.
    fn new(config: &str) -> Project {
        let project = Project {
            tmp: tempfile::tempdir().unwrap(),
        };
        for dir in ["demo/.git", "config/rexomp", "bin", "state/tmp"] {
            fs::create_dir_all(project.path(dir)).unwrap();
        }
        for agent in ["omp", "claude"] {
            symlink(format!("{STUBS}/agent"), project.path("bin").join(agent)).unwrap();
        }
        fs::write(project.path("brief.md"), "# Brief\n").unwrap();
        project.configure(config);
        project.tabs(&json!([project.tab("p", "b")]));
        project
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    fn configure(&self, config: &str) {
        let config = format!("{BASE}{config}");
        fs::write(self.path("config/rexomp/config.toml"), config).unwrap();
    }

    /// A rexompTab as rexomp 1.62 recorded it.
    fn tab(&self, slug: &str, block: &str) -> Value {
        json!({
            "slug": slug, "type": "Fix", "title": slug, "branch": "", "base": "",
            "worktree": self.path("demo"), "links": [], "created_at": 1, "in_place": true,
            "location_policy": "none", "prepared": false, "rex_session": "s", "window": "w",
            "spawned_by": "01MAYTFX6YAASK48KPPXY9F4TP", "status": "active", "tab": "open",
            "block": block, "agent": "claude",
        })
    }

    fn tabs(&self, tabs: &Value) {
        let doc = json!({"schema": 2, "seq": 1, "rexomp_tabs": tabs});
        fs::write(self.path("state/rexomp-tabs.json"), doc.to_string()).unwrap();
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_rexomp"))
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
            .env("REXOMP_BIN", BIN.trim())
            .env("REXOMP_ROLE", "master")
            .env("REX_BLOCK", "b")
            .envs(env.iter().copied())
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str], env: &[(&str, &str)]) -> String {
        let output = self.run(args, env);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {errors}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn refused(&self, args: &[&str], env: &[(&str, &str)]) -> String {
        let before = (self.calls(), self.intents());
        let output = self.run(args, env);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert_eq!((self.calls(), self.intents()), before, "{args:?}");
        String::from_utf8(output.stderr).unwrap()
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.path("calls")).unwrap_or_default()
    }

    fn intents(&self) -> usize {
        fs::read_dir(self.path("state/intents"))
            .into_iter()
            .flatten()
            .filter(|entry| entry.as_ref().unwrap().path().is_file())
            .count()
    }

    /// The arguments of the pane opened last.
    fn opened(&self) -> Vec<String> {
        let calls = self.calls();
        let line = calls.lines().rfind(|line| line.contains(BIN)).unwrap();
        let args = line.rsplit_once(BIN).unwrap().1;
        args.split_whitespace().map(str::to_owned).collect()
    }

    /// Runs what the pane opened last runs; `env` as its agent prints its environment.
    fn enter(&self, env: &[(&str, &str)]) -> String {
        let opened = self.opened();
        let args: Vec<&str> = opened.iter().map(String::as_str).collect();
        self.ok(&args, env)
    }

    /// The agent the pane opened last becomes, with its model and effort.
    fn started(&self) -> String {
        self.enter(&[]);
        self.last_agent()
    }

    fn last_agent(&self) -> String {
        let calls = self.calls();
        let line = calls
            .lines()
            .rfind(|line| line.contains("--append-system-prompt"))
            .unwrap();
        let words: Vec<&str> = line.split_whitespace().collect();
        let value = |flags: &[&str]| {
            words
                .windows(2)
                .find(|pair| flags.contains(&pair[0]))
                .map_or("-", |pair| pair[1])
        };
        format!(
            "{} {} {}",
            words[0],
            value(&["--model"]),
            value(&["--effort", "--thinking"])
        )
    }

    fn spawn(&self, slug: &str, flags: &[&str], env: &[(&str, &str)]) {
        let brief = self.path("brief.md").display().to_string();
        self.ok(&[&["spawn", slug, "--brief", &brief], flags].concat(), env);
    }

    /// The agent, model and effort of a new child of `p`.
    fn child(&self, slug: &str, flags: &[&str]) -> String {
        self.spawn(slug, &[&["--parent", "--yes"], flags].concat(), PARENT);
        self.started()
    }

    fn respawned(&self, slug: &str, flags: &[&str]) -> String {
        self.ok(&[&["respawn", slug], flags].concat(), CLOSED);
        self.started()
    }

    fn prompt(&self, slug: &str) -> String {
        fs::read_to_string(self.path(&format!("state/prompts/rexomp_tab/{slug}.md"))).unwrap()
    }

    fn master(&self, args: &[&str]) -> String {
        self.ok(args, &[]);
        self.last_agent()
    }

    /// What the master's own hook reports once its session exists.
    fn report_session(&self) {
        let session = self.path("session.jsonl");
        fs::write(&session, "{}").unwrap();
        let params = json!({"id": "b", "block": "b", "pid": 1, "session_file": session});
        self.ok(&["_ext", SESSION_HOOK, &params.to_string()], &[]);
    }
}

#[test]
fn a_child_takes_its_own_keys_then_the_tabs_then_the_harness_s_defaults_and_each_flag_wins() {
    let project = Project::new("");
    assert_eq!(project.child("none", &[]), "claude - -");
    project.configure(TAB);
    assert_eq!(project.child("tabs", &[]), "claude tab-model low");
    project.configure(&format!(
        "child_tab = \"omp\"\n[models]\nchild_tab = \"m:high\"\n{TAB}child_tab = \"max\"\n"
    ));
    assert_eq!(project.child("own", &[]), "omp m:high -");
    assert_eq!(project.child("model", &["--model", "x"]), "omp x -");
    // omp's `--thinking` wins over the level of the model.
    assert_eq!(
        project.child("effort", &["--effort", "off"]),
        "omp m:high off"
    );
    assert_eq!(
        project.child("agent", &["--agent", "claude"]),
        "claude tab-model max"
    );
    project.spawn("top", &[], &[]);
    assert_eq!(project.started(), "claude tab-model low");
}

#[test]
fn an_effort_the_agent_does_not_have_is_refused_before_anything_is_created() {
    let project = Project::new("child_tab = \"omp\"\n");
    project.report_session();
    let brief = project.path("brief.md").display().to_string();
    let spawn = ["spawn", "x", "--brief", &brief, "--effort"];
    let child = ["--parent", "--yes"];
    let error = project.refused(&[&spawn[..], &["ultra"], &child].concat(), PARENT);
    assert!(
        error.contains("the agent omp (chosen by `agent.child_tab`) has no effort `ultra`"),
        "{error}"
    );
    let outside = [("REX_BLOCK", ""), ("REXOMP_ROLE", "")];
    for (args, env) in [
        (&[&spawn[..], &["minimal"]].concat()[..], &[][..]),
        (&["--effort", "none"], &[]),
        (&["--effort", "none"], &outside),
        (&["master", "--agent", "omp", "--effort", "none"], &[]),
        (&["respawn", "p", "--effort", "auto"], &[("GONE", "b")]),
    ] {
        let error = project.refused(args, env);
        assert!(error.contains("has no effort"), "{args:?}: {error}");
    }
    let missing = Project::new("child_tab = \"agy\"\n");
    let error = missing.refused(&[&spawn[..4], &child].concat(), PARENT);
    assert!(error.contains("(chosen by `agent.child_tab`)"), "{error}");
}

#[test]
fn a_reopened_tab_keeps_what_it_started_with_and_a_flag_replaces_one_value_for_good() {
    let project = Project::new(TAB);
    assert_eq!(project.child("c", &[]), "claude tab-model low");
    project.configure(CHANGED);
    assert_eq!(project.respawned("c", &[]), "claude tab-model low");
    assert_eq!(
        project.respawned("c", &["--effort", "high"]),
        "claude tab-model high"
    );
    assert_eq!(project.respawned("c", &["--model", "x"]), "claude x high");
    assert_eq!(project.respawned("c", &[]), "claude x high");

    // Started on the harness's defaults: they are kept too.
    project.configure("");
    assert_eq!(project.child("bare", &[]), "claude - -");
    project.configure(CHANGED);
    assert_eq!(project.respawned("bare", &[]), "claude - -");
}

#[test]
fn a_tab_recorded_before_follows_the_config_but_for_what_was_named() {
    let project = Project::new(TAB);
    let mut child = project.tab("c", "b2");
    child["parent"] = json!("p");
    let mut named = project.tab("named", "b2");
    named["model"] = json!("asked");
    project.tabs(&json!([project.tab("p", "b"), child, named]));
    assert_eq!(project.respawned("c", &[]), "claude tab-model low");
    assert_eq!(project.respawned("named", &[]), "claude asked low");
    project.configure(&format!("{CHANGED}child_tab = \"high\"\n"));
    assert_eq!(project.respawned("c", &[]), "claude new-model high");
    assert_eq!(project.respawned("named", &[]), "claude asked max");
    assert_eq!(
        project.respawned("c", &["--effort", "low"]),
        "claude new-model low"
    );
    project.configure(TAB);
    assert_eq!(project.respawned("c", &[]), "claude tab-model low");
}

#[test]
fn a_resumed_master_keeps_what_it_started_with_and_one_recorded_before_does_not() {
    let project = Project::new(TAB);
    assert_eq!(project.master(&["master"]), "claude master-model low");
    project.report_session();
    project.configure(CHANGED);
    assert_eq!(project.master(&["resume"]), "claude master-model low");
    assert_eq!(
        project.master(&["resume", "--effort", "high"]),
        "claude master-model high"
    );
    assert_eq!(project.master(&["resume"]), "claude master-model high");
    assert_eq!(
        project.master(&["--model", "x"]),
        "claude x max",
        "a new one follows the config"
    );

    let old = Project::new(TAB);
    let session = old.path("session.jsonl");
    fs::write(&session, "{}").unwrap();
    let doc = json!({"schema": 2, "seq": 1, "masters": [{
        "id": "bm", "block": "bm", "rex_session": "s", "window": "w", "agent": "claude",
        "session_file": session, "started_at": 1, "last_active_at": 1,
    }]});
    fs::write(old.path("state/masters.json"), doc.to_string()).unwrap();
    assert_eq!(old.master(&["resume"]), "claude master-model low");
    old.configure(CHANGED);
    assert_eq!(old.master(&["resume"]), "claude new-model max");
}

#[test]
fn a_master_restarted_before_its_session_keeps_its_defaults() {
    let project = Project::new(CHANGED);
    let restarted = ["master", "--agent", "claude", "--defaults"];
    let low = r#"{"effort":"low"}"#;
    assert_eq!(
        project.master(&[&restarted[..], &[low]].concat()),
        "claude - low"
    );
    project.report_session();
    assert_eq!(project.master(&["resume"]), "claude - low");
}

#[test]
fn outside_rex_the_new_session_gets_the_effort() {
    let project = Project::new("");
    project.ok(
        &["--model", "m", "--effort", "high"],
        &[("REX_BLOCK", ""), ("REXOMP_ROLE", "")],
    );
    assert_eq!(
        project.opened().join(" "),
        "master --agent claude --model m --effort high"
    );
}

#[test]
fn an_omp_role_is_kept_as_it_was_resolved() {
    let project = Project::new("child_tab = \"omp\"\n");
    let omp = project.path("bin/omp");
    let knows = |roles: &str| {
        let _ = fs::remove_file(&omp);
        let answer = json!({"value": {roles: "a/b"}});
        fs::write(
            &omp,
            format!("#!/bin/sh\n[ \"$1\" = config ] && echo '{answer}' && exit\necho \"omp $*\" >> \"$CALLS\"\n"),
        )
        .unwrap();
        fs::set_permissions(&omp, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let _ = fs::remove_dir_all(project.path("state/cache"));
    };
    knows("other");
    assert_eq!(project.child("unknown", &[]), "omp - -");
    knows("rexomp-tab");
    assert_eq!(project.child("known", &[]), "omp @rexomp-tab -");
    assert_eq!(project.respawned("unknown", &[]), "omp - -");
    project.configure("child_tab = \"omp\"\n[models]\nchild_tab = \"changed\"\n");
    assert_eq!(project.respawned("known", &[]), "omp @rexomp-tab -");
}

#[test]
fn two_tabs_started_together_each_have_their_prompt() {
    let project = Project::new("");
    project.spawn("one", &[], &[]);
    let one = project.opened();
    project.spawn("two", &[], &[]);
    project.started();
    let args: Vec<&str> = one.iter().map(String::as_str).collect();
    project.ok(&args, &[]);
    for slug in ["one", "two"] {
        let prompt = project.prompt(slug);
        assert!(prompt.contains(&format!("slug `{slug}`")), "{slug}");
        let path = format!("state/prompts/rexomp_tab/{slug}.md");
        assert!(project.calls().contains(&path), "{slug}");
    }
}

#[test]
fn a_child_s_subagents_follow_its_policy_at_each_start() {
    let policy = |child: &str| {
        format!(
            "[subagents]\nuse = \"only\"\n[subagents.use_by_role]\nchild_tab = \"{child}\"\n{CODER}"
        )
    };
    let project = Project::new(&policy("native"));
    let seen = |slug: &str| {
        let env = project.enter(&[("REXOMP_TEST_AGENT_CMD", "env")]);
        let set = |name: &str| env.lines().any(|line| line.starts_with(name));
        (
            project.prompt(slug).contains("`coder`"),
            set("REXOMP_SUBAGENTS="),
            set("REXOMP_NATIVE_REFUSAL="),
        )
    };
    project.child("c", &[]);
    assert_eq!(seen("c"), (true, true, false));
    assert!(!project.prompt("c").contains("you MUST hand it"));
    project.configure(&policy("off"));
    project.respawned("c", &[]);
    assert_eq!(seen("c"), (false, false, false));
    project.configure(&policy("only"));
    project.respawned("c", &[]);
    assert_eq!(seen("c"), (true, true, true));
    project.configure(&format!("{CODER}roles = [\"rexomp_tab\"]\n"));
    project.respawned("c", &[]);
    assert_eq!(seen("c"), (false, false, false));
    project.spawn("top", &[], &[]);
    project.started();
    assert_eq!(seen("top"), (true, true, false));
}
