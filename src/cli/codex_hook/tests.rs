use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::Command;

use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;
use serde_json::{Value, json};

use super::{Answer, CodexHook, INDEX_MAX, Scope};

const SESSION: &str = "01a2bd82-28d6-7be1-a996-e9932279bebc";
const CHILD: &str = "01a2bd82-8ddb-7fd1-babe-5b4216f36abf";
const BLOCK: &str = "b1";

struct Fixture {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    dir: StateDir,
}

fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let dir = StateDir::new(tmp.path().join("state"));
    fs::create_dir_all(&root).unwrap();
    dir.create().unwrap();
    fs::create_dir_all(dir.memory()).unwrap();
    Fixture {
        _tmp: tmp,
        root,
        dir,
    }
}

impl Fixture {
    /// The fields every event has, as Codex 0.180.0 sends them, with `fields` over them.
    fn hook(&self, role: &str, event: &str, fields: Value) -> CodexHook {
        let mut payload = json!({
            "session_id": SESSION,
            "turn_id": "01a2bd82-35d6-7a81-ac4a-2aaf1a48f180",
            "transcript_path": "/home/sessions/2026/12/28/rollout-2026-12-28T17-35-53-01a2bd82-28d6-7be1-a996-e9932279bebc.jsonl",
            "cwd": self.root,
            "hook_event_name": event,
            "model": "gpt-6.3-astra",
            "permission_mode": "bypassPermissions",
        });
        for (key, value) in fields.as_object().unwrap() {
            payload[key] = value.clone();
        }
        CodexHook {
            scope: Scope {
                role: role.to_owned(),
                dir: StateDir::new(self.dir.path()),
                block: BLOCK.to_owned(),
                bin: PathBuf::from("/none/rexomp"),
                slug: (role == "rexomp_tab").then(|| "w1".to_owned()),
                parent: None,
                root: Some(self.root.clone()),
                config: None,
                home: None,
                respawn_note: Some("reopened".to_owned()),
                notices: Some("what's new".to_owned()),
            },
            event: serde_json::from_value(payload).unwrap(),
        }
    }

    fn answer(&self, role: &str, event: &str, fields: Value) -> Answer {
        self.hook(role, event, fields).answer()
    }

    fn json(&self, role: &str, event: &str, fields: Value) -> Option<Value> {
        self.answer(role, event, fields).json
    }

    fn listen(&self) -> UnixListener {
        UnixListener::bind(self.dir.socket()).unwrap()
    }

    fn post(&self, target: &InboxTarget, id: &str) {
        let message = InboxMessage {
            id: id.to_owned(),
            kind: MessageKind::Item,
            from: "dashboard".to_owned(),
            text: format!("text of {id}"),
            reference: None,
        };
        assert!(Inbox::post_to(&self.dir, target, &message).unwrap());
    }

    fn is_done(&self, target: &InboxTarget, id: &str) -> bool {
        target
            .root(&self.dir)
            .unwrap()
            .join("done")
            .join(format!("{id}.json"))
            .exists()
    }
}

fn received(listener: &UnixListener) -> Option<Value> {
    listener.set_nonblocking(true).unwrap();
    let (stream, _) = listener.accept().ok()?;
    stream.set_nonblocking(false).unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    let message: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(message["method"], "agent.report");
    Some(message["params"].clone())
}

fn denial(answer: Option<Value>) -> Option<String> {
    let answer = answer?;
    let output = &answer["hookSpecificOutput"];
    assert_eq!(output["hookEventName"], "PreToolUse");
    assert_eq!(output["permissionDecision"], "deny");
    output["permissionDecisionReason"]
        .as_str()
        .map(str::to_owned)
}

fn context(answer: &Option<Value>) -> Option<&str> {
    answer.as_ref()?["hookSpecificOutput"]["additionalContext"].as_str()
}

fn patch(headers: &str) -> Value {
    json!({
        "tool_name": "apply_patch",
        "tool_input": {"command": format!("*** Begin Patch\n{headers}\n*** End Patch")},
        "tool_use_id": "exec-4821a0bc-a679-45a2-b4af-bcb814625961",
        "tool_target_is_remote": false,
    })
}

fn bash(command: &str) -> Value {
    json!({"tool_name": "Bash", "tool_input": {"command": command}, "tool_use_id": "call_1"})
}

fn prompt(text: &str) -> Value {
    json!({"prompt": text})
}

#[test]
fn a_patch_is_judged_on_every_path_it_names() {
    let f = fixture();
    let judge = |role: &str, headers: &str| denial(f.json(role, "PreToolUse", patch(headers)));
    assert!(
        judge("master", "*** Add File: a dir/new.txt\n+x")
            .is_some_and(|reason| reason.contains("rexomp master: no changes"))
    );
    let moved = format!(
        "*** Update File: /tmp/x\n*** Move to: {}/moved.txt\n@@\n-a\n+b",
        f.root.display()
    );
    assert!(judge("ask", &moved).is_some_and(|reason| reason.contains("moved.txt")));
    assert_eq!(judge("ask", "*** Add File: /tmp/x\n+x"), None);
    assert_eq!(judge("rexomp_tab", "*** Delete File: del.txt"), None);
}

#[test]
fn a_tool_call_the_guard_cannot_read_is_refused() {
    let f = fixture();
    let judge = |fields: Value| denial(f.json("rexomp_tab", "PreToolUse", fields));
    assert!(judge(patch("")).is_some_and(|reason| reason.contains("cannot tell which files")));
    for fields in [
        json!({"tool_name": "apply_patch", "tool_input": {}}),
        json!({"tool_name": "Bash", "tool_input": {"command": ["ls"]}}),
        json!({"tool_name": "Bash"}),
        json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "cwd": null}),
    ] {
        assert!(judge(fields).is_some_and(|reason| reason.contains("could not run")));
    }
}

#[test]
fn rex_split_is_refused_for_a_subagent_too_and_other_tools_pass() {
    let f = fixture();
    let judge = |fields: Value| denial(f.json("rexomp_tab", "PreToolUse", fields));
    let mut split = bash("cd x && rex split -- npm run dev");
    split["agent_id"] = json!(CHILD);
    assert!(judge(split).is_some_and(|reason| reason.contains("rexomp term --label")));
    assert_eq!(judge(bash("ls")), None);
    assert_eq!(
        judge(
            json!({"tool_name": "collaborationspawn_agent", "tool_input": {"task_name": "probe", "message": "say hi"}})
        ),
        None
    );
}

#[test]
fn the_main_agents_status_reaches_the_core() {
    let f = fixture();
    let core = f.listen();
    let sent = |event: &str, fields: Value| {
        f.answer("rexomp_tab", event, fields);
        received(&core)
    };
    let report = |fields: Value| {
        let mut report = json!({"block": BLOCK, "role": "rexomp_tab", "slug": "w1"});
        for (key, value) in fields.as_object().unwrap() {
            report[key] = value.clone();
        }
        Some(report)
    };
    let idle = report(json!({"state": "idle", "activity": ""}));
    assert_eq!(
        sent("UserPromptSubmit", prompt("go")),
        report(json!({"state": "working"}))
    );
    assert_eq!(
        sent("PreToolUse", bash("\ncargo  test\necho")),
        report(json!({"activity": "cargo test"}))
    );
    assert_eq!(
        sent("PreToolUse", patch("*** Add File: x")),
        report(json!({"activity": "apply_patch"}))
    );
    assert_eq!(sent("Stop", json!({"stop_hook_active": false})), idle);
    assert_eq!(sent("Stop", json!({"stop_hook_active": true})), idle);
    assert_eq!(sent("Interrupt", json!({})), idle);
    for event in ["PreToolUse", "UserPromptSubmit"] {
        let mut fields = bash("ls");
        fields["agent_id"] = json!(CHILD);
        assert_eq!(sent(event, fields), None, "a subagent's {event}");
    }
    assert_eq!(
        sent("PreToolUse", bash("rex split")),
        None,
        "refused, never run"
    );
}

#[test]
fn a_plan_becomes_the_work_panes_todo() {
    let f = fixture();
    let core = f.listen();
    let plan = json!({
        "tool_name": "update_plan",
        "tool_input": {"explanation": "x", "plan": [
            {"step": "Read", "status": "completed"},
            {"step": "Fix", "status": "in_progress"},
        ]},
        "tool_response": "Plan updated",
    });
    assert_eq!(f.json("ask", "PostToolUse", plan.clone()), None);
    assert_eq!(
        received(&core).unwrap()["todo"],
        json!({"phases": [{"name": "Tasks", "tasks": [
            {"content": "Read", "status": "completed"},
            {"content": "Fix", "status": "in_progress"},
        ]}]})
    );
    let mut child = plan;
    child["agent_id"] = json!(CHILD);
    f.answer("ask", "PostToolUse", child);
    f.answer(
        "ask",
        "PostToolUse",
        json!({"tool_name": "update_plan", "tool_input": {}}),
    );
    f.answer("ask", "PostToolUse", bash("ls"));
    assert_eq!(received(&core), None);
}

#[test]
fn a_pings_own_turn_marks_it_done_and_only_it() {
    let f = fixture();
    let masters = InboxTarget::Masters;
    for id in ["m1", "m2", "m3"] {
        f.post(&masters, id);
    }
    for id in ["m1", "m2"] {
        Inbox::claim_in(&f.dir, &masters, BLOCK, id).unwrap();
    }
    let submit = |role: &str, text: &str| f.answer(role, "UserPromptSubmit", prompt(text));
    submit("ask", "REXOMP-PING m1 item: text of m1");
    submit("master", "about REXOMP-PING m1");
    submit("master", "REXOMP-PING ../new/m1 x");
    assert!(!f.is_done(&masters, "m1"));

    submit("master", "REXOMP-PING m1 item: text of m1");
    assert!(f.is_done(&masters, "m1"));
    assert!(!f.is_done(&masters, "m2"));

    submit("master", "REXOMP-PING m3 item: text of m3");
    assert!(f.is_done(&masters, "m3"), "delivered while back in new/");
}

#[test]
fn a_turn_gets_the_held_pings_then_releases_them() {
    let f = fixture();
    let tab = InboxTarget::Tab("w1".to_owned());
    for id in ["m1", "m2"] {
        f.post(&tab, id);
        Inbox::claim_in(&f.dir, &tab, BLOCK, id).unwrap();
        Inbox::hold_in(&f.dir, &tab, BLOCK, id).unwrap();
    }
    let hook = f.hook("rexomp_tab", "UserPromptSubmit", prompt("hello"));
    let answer = hook.answer();
    let text = context(&answer.json).unwrap();
    assert!(text.starts_with("REXOMP-PING m1 item"));
    assert!(text.contains("\n\nREXOMP-PING m2 item"));
    assert!(answer.holds_pings);
    assert!(!f.is_done(&tab, "m1"), "not before the answer is written");
    hook.release_held();
    assert!(f.is_done(&tab, "m1") && f.is_done(&tab, "m2"));
    let next = hook.answer();
    assert_eq!(next.json, None);
    assert!(!next.holds_pings);
}

#[test]
fn a_master_gets_the_memory_index_at_start_then_only_when_it_changed() {
    let f = fixture();
    let readme = f.dir.memory().join("README.md");
    fs::write(&readme, "- one").unwrap();
    let start = |source: &str| f.json("master", "SessionStart", json!({"source": source}));
    let submit = || f.json("master", "UserPromptSubmit", prompt("hi"));
    let given = "rexomp memory index, updated:\n\n- one";
    let started = start("resume");
    assert_eq!(context(&started), Some(given));
    assert_eq!(started.unwrap()["systemMessage"], "what's new");
    assert_eq!(submit(), None);
    let compacted = start("compact");
    assert_eq!(context(&compacted), Some(given));
    assert_eq!(compacted.unwrap().get("systemMessage"), None);
    fs::write(&readme, "- two").unwrap();
    assert!(context(&submit()).is_some_and(|text| text.ends_with("- two")));
    assert_eq!(submit(), None);
}

#[test]
fn a_resumed_session_gets_only_the_changed_lines_of_its_role_prompt_once() {
    let f = fixture();
    let record = |prompt: &str, new| CodexHook::record_prompt(&f.dir, SESSION, prompt, new);
    let start = |source: &str| f.json("ask", "SessionStart", json!({"source": source}));
    record("# ask\n- old rule\n- kept", true);
    assert_eq!(start("resume"), None, "a new session has it");
    record("# ask\n- new rule\n- kept", false);
    let told = start("resume");
    let text = context(&told).unwrap();
    assert!(text.ends_with("\n\n- new rule"), "{text}");
    assert_eq!(start("resume"), None);

    record("# ask\n- newer rule", false);
    assert_eq!(start("compact"), None, "rebuilt with the new prompt");
    assert_eq!(start("resume"), None);
}

#[test]
fn a_long_index_is_cut_at_a_line() {
    let line = format!("- {}\n", "é".repeat(100));
    let capped = CodexHook::cap_index(line.repeat(20));
    assert!(capped.len() < INDEX_MAX + 80);
    assert!(capped.contains("é\n… (index truncated"));
    assert_eq!(CodexHook::cap_index(line.clone()), line);
    assert!(CodexHook::cap_index("é".repeat(2000)).contains("é\n… (index"));
}

#[test]
fn a_reopened_tab_gets_the_respawn_note_when_it_opens() {
    let f = fixture();
    let start = |role: &str, source: &str| f.json(role, "SessionStart", json!({"source": source}));
    assert_eq!(context(&start("rexomp_tab", "resume")), Some("reopened"));
    assert_eq!(start("rexomp_tab", "compact"), None);
    assert_eq!(start("ask", "resume"), None);
}

#[test]
fn a_changed_checkout_continues_the_turn_once_and_never_a_continued_stop() {
    let f = fixture();
    let init = Command::new("git")
        .arg("-C")
        .arg(&f.root)
        .args(["init", "-q"])
        .status()
        .unwrap();
    assert!(init.success());
    let core = f.listen();
    let stop = |role: &str, active: bool| f.json(role, "Stop", json!({"stop_hook_active": active}));
    f.answer("ask", "SessionStart", json!({"source": "resume"}));
    f.answer("rexomp_tab", "SessionStart", json!({"source": "resume"}));
    fs::write(f.root.join("a.txt"), "agent").unwrap();
    assert_eq!(stop("rexomp_tab", false), None);
    assert_eq!(stop("ask", true), None);
    while received(&core).is_some() {}
    let blocked = stop("ask", false).unwrap();
    assert_eq!(blocked["decision"], "block");
    assert!(blocked["reason"].as_str().unwrap().contains("- a.txt"));
    assert_eq!(received(&core), None, "still working");
    assert_eq!(stop("ask", false), None);
    assert_eq!(received(&core).unwrap()["state"], "idle");
}

#[test]
fn events_without_a_job_get_no_answer() {
    let f = fixture();
    for (event, fields) in [
        ("SessionEnd", json!({"reason": "other"})),
        (
            "SubagentStart",
            json!({"agent_id": CHILD, "transcript_path": null}),
        ),
        (
            "SubagentStop",
            json!({"agent_id": CHILD, "agent_type": "default", "stop_hook_active": false}),
        ),
        ("PostToolUse", bash("ls")),
    ] {
        assert_eq!(f.json("ask", event, fields), None, "{event}");
    }
}
