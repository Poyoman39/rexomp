//! `rexomp sub` and `_sub` on the real binary, with stub programs on its PATH and no core.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};
use tempfile::TempDir;

const STUBS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stubs");
const CONFIG: &str = r#"
[subagents.coder]
description = "Writes code"
agent = "omp"
model = "m1"
prompt = "Be brief."
[subagents.reader]
description = "Reads"
agent = "codex"
write = false
[subagents.old]
description = "Disabled"
agent = "omp"
enabled = false
"#;
const TAB: &str = "b1";
const MASTER: &str = "bm";
const CHILD: &str = "bc";
/// A settings role, its block and its environment.
type CallerCase = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);
/// The last one is a plain shell.
const CALLERS: [CallerCase; 5] = [
    ("master", MASTER, &[]),
    ("rexomp_tab", TAB, &[]),
    // The environment of a child says `rexomp_tab`.
    ("child_tab", CHILD, &[("REXOMP_ROLE", "rexomp_tab")]),
    ("ask", "ba", &[("REXOMP_ROLE", "ask")]),
    ("", "bs", &[]),
];

struct Project {
    tmp: TempDir,
}

impl Project {
    /// A rexompTab in block `b1` and a master in `bm`; omp is installed, codex is not.
    fn new() -> Project {
        let project = Project {
            tmp: tempfile::tempdir().unwrap(),
        };
        for dir in ["demo/.git", "tab", "config/rexomp", "bin", "state/tmp"] {
            fs::create_dir_all(project.path(dir)).unwrap();
        }
        symlink(format!("{STUBS}/agent"), project.path("bin/omp")).unwrap();
        project.configure(CONFIG);
        let master = json!({
            "id": MASTER, "block": MASTER, "rex_session": "s", "window": "w",
            "started_at": 1, "last_active_at": 1,
        });
        let tab = json!({
            "slug": "x", "type": "Fix", "title": "x", "branch": "x", "base": "main",
            "worktree": project.path("tab"), "links": [], "created_at": 1,
            "location_policy": "auto", "prepared": false,
            "spawned_by": "01MAYTFX6YAASK48KPPXY9F4TP", "status": "active", "tab": "open",
            "block": TAB, "agent": "omp",
        });
        project.write("masters", &json!([master]));
        project.write("rexomp-tabs", &json!([tab]));
        project
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().canonicalize().unwrap().join(name)
    }

    fn configure(&self, config: &str) {
        fs::write(self.path("config/rexomp/config.toml"), config).unwrap();
    }

    fn write(&self, doc: &str, value: &Value) {
        let mut file = json!({"schema": 2, "seq": 1});
        file[doc.replace('-', "_")] = value.clone();
        fs::write(self.path(&format!("state/{doc}.json")), file.to_string()).unwrap();
    }

    fn command(&self, args: &[&str], block: &str, env: &[(&str, &str)]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rexomp"));
        command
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
            .env("REX_BLOCK", block)
            .stdin(Stdio::null())
            .envs(env.iter().copied());
        command
    }

    fn run(&self, args: &[&str], block: &str, env: &[(&str, &str)]) -> Output {
        self.command(args, block, env).output().unwrap()
    }

    fn ok(&self, args: &[&str], block: &str, env: &[(&str, &str)]) -> String {
        let output = self.run(args, block, env);
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {errors}");
        String::from_utf8(output.stdout).unwrap()
    }

    fn refused(&self, args: &[&str], block: &str, env: &[(&str, &str)]) -> String {
        let output = self.run(args, block, env);
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        String::from_utf8(output.stderr).unwrap()
    }

    /// A child of the tab `x`, in block `bc`.
    fn add_child(&self) {
        let file = self.path("state/rexomp-tabs.json");
        let mut doc: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        let mut child = doc["rexomp_tabs"][0].clone();
        child["slug"] = json!("y");
        child["block"] = json!(CHILD);
        child["parent"] = json!("x");
        doc["rexomp_tabs"].as_array_mut().unwrap().push(child);
        fs::write(file, doc.to_string()).unwrap();
    }

    /// Starts `coder` from `block` and returns its id.
    fn start(&self, block: &str) -> String {
        let line = self.ok(&["sub", "coder", "fix it"], block, &[]);
        assert_eq!(line.lines().count(), 1);
        line.split_once('(')
            .unwrap()
            .1
            .split_once(')')
            .unwrap()
            .0
            .to_owned()
    }

    fn subs(&self) -> Vec<Value> {
        serde_json::from_str(&self.ok(&["sub", "ls", "--json"], "", &[])).unwrap()
    }

    fn sub(&self, id: &str) -> Value {
        self.subs().into_iter().find(|sub| sub["id"] == id).unwrap()
    }

    /// Records `id` as the core would have left it.
    fn settle(&self, id: &str, changes: Value) {
        let mut subs: serde_json::Map<String, Value> = self
            .subs()
            .into_iter()
            .map(|sub| (sub["id"].as_str().unwrap().to_owned(), sub))
            .collect();
        for (key, value) in changes.as_object().unwrap() {
            subs[id][key] = value.clone();
        }
        self.write("subs", &Value::Object(subs));
        let _ = fs::remove_dir_all(self.path("state/intents"));
        fs::write(self.path("calls"), "").unwrap();
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.path("calls")).unwrap_or_default()
    }

    fn inbox(&self, id: &str) -> Vec<Value> {
        files(&self.path(&format!("state/inbox/subs/{id}/new")))
            .iter()
            .map(|file| serde_json::from_str(&fs::read_to_string(file).unwrap()).unwrap())
            .collect()
    }

    fn assert_nothing_left(&self) {
        assert_eq!(self.subs(), Vec::<Value>::new());
        assert_eq!(files(&self.path("state/subs")), Vec::<PathBuf>::new());
        assert_eq!(files(&self.path("state/inbox/subs")), Vec::<PathBuf>::new());
    }
}

fn files(dir: &std::path::Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .map(|entry| entry.unwrap().path())
        .collect()
}

#[test]
fn a_start_records_the_sub_under_its_recorded_caller_and_opens_a_hidden_block() {
    let project = Project::new();
    // The environment lies about the role.
    let line = project.ok(
        &["sub", "coder", "fix", "it"],
        TAB,
        &[("REXOMP_ROLE", "master")],
    );
    let subs = project.subs();
    let sub = &subs[0];
    let id = sub["id"].as_str().unwrap();
    assert_eq!(
        line,
        format!(
            "started coder \"fix it\" ({id}): a ping brings its answer, end your turn meanwhile\n"
        )
    );
    assert_eq!(
        sub["caller"],
        json!({"block": TAB, "role": "rexomp_tab", "slug": "x"})
    );
    assert_eq!(sub["cwd"], json!(project.path("tab")));
    assert_eq!(
        [&sub["agent"], &sub["model"], &sub["status"], &sub["block"]],
        ["omp", "m1", "starting", "b9"]
    );
    let calls = project.calls();
    let opened = calls
        .lines()
        .find(|line| line.contains("session.new_block"))
        .unwrap();
    assert!(opened.contains(&format!("\"_sub\",\"{id}\"")), "{opened}");
    assert!(opened.contains("\"Subagent: fix it\""), "{opened}");
    let task = project.path(&format!("state/subs/{id}/task.md"));
    assert_eq!(fs::read_to_string(task).unwrap(), "fix it");
}

#[test]
fn a_task_comes_from_stdin_too_and_a_caller_without_pings_is_told_where_the_answer_goes() {
    let project = Project::new();
    let mut child = project
        .command(&["sub", "coder", "--title", "Fix\n\"both\""], MASTER, &[])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let task = "fix `a`\nand \"b\"\n";
    child
        .stdin
        .take()
        .unwrap()
        .write_all(task.as_bytes())
        .unwrap();
    let line = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    let subs = project.subs();
    let id = subs[0]["id"].as_str().unwrap();
    assert_eq!(
        subs[0]["caller"],
        json!({"block": MASTER, "role": "master"})
    );
    assert_eq!(subs[0]["title"], "Fix \"both\"");
    assert!(line.starts_with(&format!("started coder \"Fix 'both'\" ({id})")));
    assert_eq!(subs[0]["cwd"], json!(project.path("demo")));
    let folder = project.path(&format!("state/subs/{id}"));
    assert_eq!(fs::read_to_string(folder.join("task.md")).unwrap(), task);
    assert!(line.contains(&folder.join("answer.md").display().to_string()));
    let told = project.ok(&["sub", "coder", "x"], MASTER, &[("REXOMP_SUBAGENTS", "1")]);
    assert!(told.contains("a ping brings its answer"), "{told}");
}

#[test]
fn a_refused_start_leaves_nothing_behind() {
    let project = Project::new();
    let sub = [("REXOMP_SUB", "k")];
    for (args, block, env, reason) in [
        (["coder", "x"], "", &[][..], "no REX_BLOCK"),
        (["coder", "x"], TAB, &sub[..], "a subagent has no subagents"),
        (["codr", "x"], TAB, &[], "the known ones: coder, reader"),
        (["old", "x"], TAB, &[], "`old` is disabled"),
        (["coder", " "], TAB, &[], "nothing to hand over"),
        (
            ["reader", "x"],
            TAB,
            &[],
            "codex is not installed (chosen by `subagents.reader.agent`)",
        ),
        (["coder", "x"], TAB, &[("GONE", TAB)], "rex"),
        (["coder", "x"], TAB, &[("ON_BLOCK", "false")], "rex"),
    ] {
        // Else the Codex of the ChatGPT app counts as installed.
        if args[0] == "reader" && std::path::Path::new("/Applications/ChatGPT.app").exists() {
            continue;
        }
        let error = project.refused(&["sub", args[0], args[1]], block, env);
        assert!(error.contains(reason), "{args:?}: {error}");
        project.assert_nothing_left();
    }
    for (config, reason) in [
        ("", "no subagent is defined"),
        ("subagents.use = \"off\"\n", "subagents are off"),
    ] {
        project.configure(config);
        let error = project.refused(&["sub", "coder", "x"], TAB, &[]);
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn a_def_starts_for_its_roles_and_for_the_user_s_shell_only() {
    for (allowed, ..) in &CALLERS[..4] {
        let project = Project::new();
        project.add_child();
        let roles = format!("roles = [\"{allowed}\"]\nmodel =");
        project.configure(&CONFIG.replacen("model =", &roles, 1));
        for (role, block, env) in CALLERS
            .iter()
            .filter(|(role, ..)| role != allowed && !role.is_empty())
        {
            let error = project.refused(&["sub", "coder", "x"], block, env);
            assert!(
                error.contains(&format!(
                    "`coder` is not for the role `{role}`: `subagents.coder.roles` names only {allowed}"
                )),
                "{error}"
            );
            let error = project.refused(&["sub", "codr", "x"], block, env);
            assert!(error.contains("the known ones: reader\n"), "{error}");
            project.assert_nothing_left();
        }
        for (_, block, env) in CALLERS
            .iter()
            .filter(|(role, ..)| role == allowed || role.is_empty())
        {
            project.ok(&["sub", "coder", "x"], block, env);
            let error = project.refused(&["sub", "codr", "x"], block, env);
            assert!(error.contains("the known ones: coder, reader\n"), "{error}");
        }
        // A child is recorded as the rexompTab it is.
        if *allowed == "child_tab" {
            let caller = json!({"block": CHILD, "role": "rexomp_tab", "slug": "y"});
            assert!(project.subs().iter().any(|sub| sub["caller"] == caller));
        }
    }
}

#[test]
fn a_role_whose_policy_is_off_starts_none() {
    let project = Project::new();
    project.add_child();
    project.configure(&format!(
        "[subagents.use_by_role]\nchild_tab = \"off\"\n{CONFIG}"
    ));
    let error = project.refused(&["sub", "coder", "x"], CHILD, &[]);
    assert!(
        error.contains("off for the role `child_tab`: `subagents.use_by_role.child_tab`"),
        "{error}"
    );
    project.assert_nothing_left();
    project.start(TAB);

    project.configure(&format!(
        "[subagents]\nuse = \"off\"\n[subagents.use_by_role]\nchild_tab = \"native\"\n{CONFIG}"
    ));
    project.start(CHILD);
    let error = project.refused(&["sub", "coder", "x"], "bs", &[]);
    assert!(error.contains("config set subagents.use prefer"), "{error}");
}

#[test]
fn native_and_explicit_refuse_no_call() {
    let project = Project::new();
    project.configure(&format!("[subagents]\nuse = \"native\"\n{CONFIG}"));
    project.start(TAB);
    project.configure(&CONFIG.replacen("model =", "explicit = true\nmodel =", 1));
    project.start(TAB);
}

#[test]
fn a_def_that_no_longer_allows_the_caller_leaves_its_subs_reachable() {
    let project = Project::new();
    let id = project.start(TAB);
    project.configure(&CONFIG.replacen("model =", "roles = [\"master\"]\nmodel =", 1));
    project.refused(&["sub", "coder", "x"], TAB, &[]);
    project.ok(&["sub", "send", &id, "more"], TAB, &[]);
    assert_eq!(project.inbox(&id).len(), 1);
    project.settle(&id, json!({"status": "done", "ended_at": 5}));
    let line = project.ok(&["sub", "send", &id, "again"], TAB, &[("GONE", "b9")]);
    assert!(line.starts_with("reopened coder"), "{line}");
    project.ok(&["sub", "stop", &id], TAB, &[]);
}

#[test]
fn a_sub_seen_by_its_block_alone_starts_no_other() {
    let project = Project::new();
    project.start(TAB);
    let error = project.refused(&["sub", "coder", "x"], "b9", &[]);
    assert!(error.contains("a subagent has no subagents"), "{error}");
    assert_eq!(project.subs().len(), 1);
}

#[test]
fn a_sixth_start_is_refused_also_when_the_fifth_place_goes_while_its_block_opens() {
    let project = Project::new();
    (0..4).for_each(|_| {
        project.start(TAB);
    });
    let id = project.start(TAB);
    let error = project.refused(&["sub", "coder", "x"], TAB, &[]);
    assert!(error.contains("5 running, wait for a ping"), "{error}");
    assert_eq!(project.subs().len(), 5);
    // Another caller has its own five.
    project.start(MASTER);

    // The fifth start's intents, older than ours, show up only once our block is open.
    let intents = project.path("state/intents");
    let late = project.path("late");
    fs::create_dir(&late).unwrap();
    files(&intents)
        .into_iter()
        .filter(|file| {
            fs::read_to_string(file).is_ok_and(|text| text.contains(&format!("\"{id}\"")))
        })
        .for_each(|file| fs::rename(&file, late.join(file.file_name().unwrap())).unwrap());
    assert_eq!(project.subs().len(), 5);
    let folders = files(&project.path("state/subs")).len();
    let arrive = format!("mv {}/* {}", late.display(), intents.display());
    let error = project.refused(&["sub", "coder", "x"], TAB, &[("ON_BLOCK", &arrive)]);
    assert!(error.contains("5 running, wait for a ping"), "{error}");
    assert_eq!(project.subs().len(), 6);
    assert_eq!(project.sub(&id)["status"], "starting");
    assert_eq!(files(&project.path("state/subs")).len(), folders);
    assert!(project.calls().contains("block close b9"));
}

#[test]
fn the_block_runs_what_was_recorded_whatever_the_config_says_since() {
    let project = Project::new();
    let id = project.start(TAB);
    project.configure("[subagents.coder]\ndescription = \"x\"\nagent = \"claude\"\nmodel = \"m2\"\nprompt = \"Other.\"\n");
    project.ok(&["_sub", &id], "b9", &[]);
    let calls = project.calls();
    let launched = calls
        .lines()
        .rfind(|line| line.starts_with("omp "))
        .unwrap();
    assert!(
        launched.contains("m1") && !launched.contains("m2"),
        "{launched}"
    );
    assert!(launched.ends_with("fix it"), "{launched}");
    let prompt = project.path(&format!("state/subs/{id}/prompt.md"));
    let prompt = fs::read_to_string(prompt).unwrap();
    assert!(prompt.contains("Be brief.") && !prompt.contains("Other."));

    let env = |id: &str| {
        project.ok(
            &["_sub", id],
            "b9",
            &[("REXOMP_TEST_AGENT_CMD", "env; pwd")],
        )
    };
    let of_tab = env(&id);
    assert!(of_tab.contains(&format!("REXOMP_SUB={id}\n")));
    assert!(of_tab.contains("REXOMP_ROLE=sub\n"));
    assert!(!of_tab.contains("REXOMP_SUB_RIGHTS"));
    assert!(of_tab.ends_with("/tab\n"));
    project.configure(CONFIG);
    let of_master = env(&project.start(MASTER));
    assert!(of_master.contains("REXOMP_SUB_RIGHTS=limited\n"));
}

#[test]
fn a_message_reaches_a_running_sub_and_puts_a_finished_one_back_to_work() {
    let project = Project::new();
    let id = project.start(TAB);
    project.ok(&["sub", "send", &id, "and", "the docs"], TAB, &[]);
    let inbox = project.inbox(&id);
    assert_eq!(
        [&inbox[0]["kind"], &inbox[0]["from"], &inbox[0]["text"]],
        ["tell", "caller", "and the docs"]
    );
    project.settle(&id, json!({"status": "done", "ended_at": 5, "answer": "a"}));
    project.ok(&["sub", "send", &id, "more"], TAB, &[]);
    assert_eq!(project.sub(&id)["status"], "working");
    assert_eq!(project.inbox(&id).len(), 2);
    assert!(!project.calls().contains("session.new_block"));

    project.settle(&id, json!({"status": "done", "ended_at": 5}));
    (0..5).for_each(|_| {
        project.start(TAB);
    });
    let error = project.refused(&["sub", "send", &id, "again"], TAB, &[]);
    assert!(error.contains("5 running"), "{error}");
    assert_eq!(project.inbox(&id).len(), 2);
}

#[test]
fn a_closed_sub_reopens_on_its_own_harness_and_session_for_who_asks() {
    let project = Project::new();
    let id = project.start(TAB);
    let session = project.path("session.jsonl");
    fs::write(&session, "{}").unwrap();
    // Its block died while the core was down.
    let done = json!({"status": "done", "ended_at": 5, "session": "u", "transcript": session});
    project.settle(&id, done);
    let before = project.sub(&id);
    project.configure("[subagents.coder]\ndescription = \"x\"\nagent = \"claude\"\n");

    let error = project.refused(
        &["sub", "send", &id, "more"],
        MASTER,
        &[("GONE", "b9"), ("ON_BLOCK", "false")],
    );
    assert!(error.contains("rex"), "{error}");
    let mut restored = before.clone();
    restored.as_object_mut().unwrap().remove("block");
    assert_eq!(project.sub(&id), restored);
    assert_eq!(project.inbox(&id), Vec::<Value>::new());

    let line = project.ok(&["sub", "send", &id, "more"], MASTER, &[("GONE", "b9")]);
    assert!(
        line.starts_with(&format!("reopened coder \"fix it\" ({id})")),
        "{line}"
    );
    let sub = project.sub(&id);
    assert_eq!(sub["caller"], json!({"block": MASTER, "role": "master"}));
    for kept in ["agent", "model", "cwd", "session", "transcript"] {
        assert_eq!(sub[kept], before[kept], "{kept}");
    }
    assert_eq!(project.inbox(&id).len(), 1);

    // Back to the tab, whose subagent runs outside a sandbox.
    project.settle(&id, json!({"caller": before["caller"]}));
    project.ok(&["_sub", &id], "b9", &[]);
    let calls = project.calls();
    let launched = calls
        .lines()
        .rfind(|line| line.starts_with("omp "))
        .unwrap();
    assert!(
        launched.contains(&session.display().to_string()),
        "{launched}"
    );
    assert!(!launched.contains("fix it"), "{launched}");
}

#[test]
fn a_message_reopens_a_sub_that_the_core_closes_while_it_is_sent() {
    let project = Project::new();
    let id = project.start(TAB);
    let subs = project.path("state/subs.json");
    let closed = project.path("closed.json");
    project.settle(&id, json!({"status": "done", "ended_at": 5, "block": null}));
    fs::rename(&subs, &closed).unwrap();
    let mut open: Value = serde_json::from_str(&fs::read_to_string(&closed).unwrap()).unwrap();
    open["subs"][&id]["block"] = json!("b9");
    fs::write(&subs, open.to_string()).unwrap();

    // Closed once the command saw it open.
    let close = format!("cp '{}' '{}'", closed.display(), subs.display());
    let line = project.ok(
        &["sub", "send", &id, "more"],
        TAB,
        &[("ON_INSPECT", &close)],
    );
    assert!(line.starts_with("reopened"), "{line}");
    assert!(project.calls().contains("session.new_block"));
    let sub = project.sub(&id);
    assert_eq!(
        (&sub["status"], &sub["block"]),
        (&json!("starting"), &json!("b9"))
    );
    assert_eq!(project.inbox(&id).len(), 1);
}

#[test]
fn a_sub_whose_folder_is_gone_is_not_reopened() {
    let project = Project::new();
    let id = project.start(TAB);
    project.settle(
        &id,
        json!({"status": "failed", "ended_at": 5, "block": null, "cwd": "/gone"}),
    );
    let error = project.refused(&["sub", "send", &id, "more"], TAB, &[]);
    assert!(error.contains("its folder /gone is gone"), "{error}");
    assert_eq!(project.sub(&id)["status"], "failed");
}

#[test]
fn stop_ends_a_running_sub_and_closes_a_finished_one() {
    let project = Project::new();
    let id = project.start(TAB);
    let stop = |env| project.ok(&["sub", "stop", &id], "panel", env);
    assert_eq!(stop(&[]), format!("stopped coder \"fix it\" ({id})\n"));
    assert_eq!(project.sub(&id)["status"], "stopped");
    assert_eq!(stop(&[]), format!("closed coder \"fix it\" ({id})\n"));
    assert!(project.calls().contains("block close b9"));
    assert_eq!(project.sub(&id)["block"], Value::Null);
    assert_eq!(
        stop(&[]),
        format!("already closed: coder \"fix it\" ({id})\n")
    );
    for verb in ["show", "hide", "open"] {
        let error = project.refused(&["sub", verb, &id], "panel", &[]);
        assert!(error.contains("is closed: `rexomp sub send"), "{error}");
    }
}

#[test]
fn hide_and_open_move_the_sub_s_own_block_whoever_asks() {
    let project = Project::new();
    let id = project.start(TAB);
    // Shown beside its caller.
    let pane = json!({
        "pane_id": "p", "block": "b9", "anchor": TAB, "kind": "sub", "label": "", "state": "running",
        "created_at": 1,
    });
    for (verb, method) in [
        ("hide", "session.detach_block"),
        ("open", "session.move_block"),
    ] {
        project.write("panes", &json!([pane]));
        project.settle(&id, json!({}));
        project.ok(&["sub", verb, &id], "panel", &[]);
        let calls = project.calls();
        let call = calls.lines().find(|line| line.contains(method)).unwrap();
        assert!(call.contains("\"block_id\":\"b9\""), "{call}");
    }
}

#[test]
fn wait_prints_the_answer_of_an_ended_sub_or_fails_without_one() {
    let project = Project::new();
    let id = project.start(TAB);
    let answer = format!("subs/{id}/answer.md");
    fs::write(project.path("state").join(&answer), "Fixed.\n").unwrap();
    project.settle(
        &id,
        json!({"status": "done", "ended_at": 5, "answer": answer}),
    );
    assert_eq!(project.ok(&["sub", "wait", &id], "", &[]), "Fixed.\n");
    project.settle(&id, json!({"status": "stopped"}));
    let error = project.refused(&["sub", "wait", &id], "", &[]);
    assert!(error.contains("without an answer: stopped"), "{error}");
    let error = project.refused(&["sub", "wait", "nope"], "", &[]);
    assert!(error.contains("no subagent nope"), "{error}");
}

#[test]
fn ls_lines_up_what_was_started() {
    let project = Project::new();
    assert_eq!(project.ok(&["sub", "ls"], "", &[]), "no subagents\n");
    let id = project.start(TAB);
    let list = project.ok(&["sub", "ls"], "", &[]);
    let row = list.lines().nth(1).unwrap();
    assert!(
        row.starts_with(&format!("{id}  coder  starting  omp    m1     -"))
            && row.ends_with("  fix it"),
        "{list}"
    );
}
