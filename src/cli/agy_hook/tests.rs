use std::fs;
use std::path::PathBuf;
use std::process::Command;

use rexomp_agent::subagents::NO_NESTING;
use rexomp_store::inbox::{Inbox, InboxTarget};
use serde_json::{Value, json};

use super::super::current_session::CurrentSession;
use super::super::hook_kit::testing::{BLOCK, Fixture, fixture, received};
use super::super::hook_kit::{Answer, files::SessionFiles};
use super::{AgentKind, AgyHook};

const SESSION: &str = "d59aa2b9-bb2d-4309-854f-eaa34965d3cd";
const CHILD: &str = "0dc0ebf6-3fa3-4f1e-9468-1ada1c94538c";
const PACKAGE: &str = "/state/agy/pkg";

impl Fixture {
    /// The fields every event has, as agy 1.6.4 sends them, with `fields` over them.
    fn agy(&self, role: &str, event: &str, fields: Value) -> AgyHook {
        let mut payload = json!({
            "artifactDirectoryPath": format!("/home/.gemini/antigravity-cli/brain/{SESSION}"),
            "conversationId": SESSION,
            "rootConversationId": SESSION,
            "cwd": self.root,
            "hookEventName": event,
            "lastUserInput": "go",
            "modelName": "gemini-4-neon-high",
            "transcriptPath": format!("/home/.gemini/antigravity-cli/brain/{SESSION}/.system_generated/logs/transcript_full.jsonl"),
            "workspacePaths": [self.root, PACKAGE],
        });
        for (key, value) in fields.as_object().unwrap() {
            payload[key] = value.clone();
        }
        AgyHook {
            scope: self.scope(role),
            package: Some(PathBuf::from(PACKAGE)),
            unsandboxed: false,
            shown: Some(SESSION.to_owned()),
            event: serde_json::from_value(payload).unwrap(),
        }
    }

    fn agy_answer(&self, role: &str, event: &str, fields: Value) -> Answer {
        self.agy(role, event, fields).answer()
    }

    fn agy_json(&self, role: &str, event: &str, fields: Value) -> Option<Value> {
        self.agy_answer(role, event, fields).json
    }

    fn denial(&self, role: &str, fields: Value) -> Option<String> {
        denial(self.agy_json(role, "PreToolUse", fields))
    }

    fn overwrite(&self, role: &str, args: Value) -> Value {
        let answer = self.agy_json(role, "PreToolUse", call("run_command", args));
        answer.map_or(Value::Null, |answer| {
            assert_eq!(answer.get("decision"), None);
            answer["overwrite"].clone()
        })
    }

    fn session_files(&self) -> SessionFiles {
        SessionFiles::new(&self.dir, AgentKind::Agy, SESSION).unwrap()
    }
}

fn denial(answer: Option<Value>) -> Option<String> {
    let answer = answer?;
    assert_eq!(answer.get("decision")?, "deny");
    Some(answer["reason"].as_str().unwrap().to_owned())
}

fn call(name: &str, args: Value) -> Value {
    json!({"stepIdx": 2, "toolCall": {"id": "toolu_01", "name": name, "args": args}})
}

fn run_command(command: &str) -> Value {
    call(
        "run_command",
        json!({"CommandLine": command, "WaitMsBeforeAsync": 5000}),
    )
}

fn write(path: &str) -> Value {
    call(
        "write_file",
        json!({"Path": path, "Content": "x\n", "Overwrite": true}),
    )
}

fn child(mut fields: Value) -> Value {
    fields["conversationId"] = json!(CHILD);
    fields
}

fn turn() -> Value {
    json!({"invocationNum": 0, "initialNumSteps": 1})
}

fn stop(continued: bool) -> Value {
    json!({
        "executionNum": u8::from(continued), "terminationReason": "NO_TOOL_CALL", "error": "",
        "fullyIdle": true, "continuationActive": continued,
    })
}

fn steps(answer: &Option<Value>) -> Vec<&str> {
    answer.as_ref().map_or_else(Vec::new, |answer| {
        answer["injectSteps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| step["systemMessage"]["systemMessage"].as_str().unwrap())
            .collect()
    })
}

#[test]
fn a_file_tool_is_judged_on_its_path_in_a_subagent_too() {
    let f = fixture();
    let inside = f.root.join("a.txt").display().to_string();
    let edit = call(
        "edit_file",
        json!({"Path": inside, "Edits": [{"Target": "one", "Replacement": "two"}]}),
    );
    for fields in [write(&inside), child(write(&inside)), write("a.txt"), edit] {
        assert!(
            f.denial("master", fields)
                .is_some_and(|reason| reason.contains("rexomp master: no changes"))
        );
    }
    assert_eq!(f.denial("ask", write("/tmp/x")), None);
    assert_eq!(f.denial("rexomp_tab", write(&inside)), None);
}

#[test]
fn no_role_writes_the_sessions_own_package() {
    let f = fixture();
    for role in ["master", "ask", "dashboard", "rexomp_tab"] {
        for path in ["/state/agy/pkg/.agents/hooks.json", "/state/agy/x/../pkg/y"] {
            assert!(
                f.denial(role, write(path))
                    .is_some_and(|reason| reason.contains("session's own hooks")),
                "{role} {path}"
            );
        }
    }
    assert_eq!(f.denial("rexomp_tab", write("/state/agy/pkg2/x")), None);
}

#[test]
fn a_tool_call_the_guard_cannot_read_is_refused() {
    let f = fixture();
    let mut no_cwd = write("/tmp/x");
    no_cwd["cwd"] = json!("");
    for fields in [
        json!({}),
        call("write_file", json!({"Content": "x"})),
        call("edit_file", json!({"Path": ["/tmp/x"]})),
        call("run_command", json!({"CommandLine": ["ls"]})),
        call("run_command", Value::Null),
        no_cwd,
    ] {
        assert!(
            f.denial("rexomp_tab", fields)
                .is_some_and(|reason| reason.contains("could not run"))
        );
    }
    let no_package = AgyHook {
        package: None,
        ..f.agy("rexomp_tab", "PreToolUse", write("/tmp/x"))
    };
    assert!(denial(no_package.answer().json).is_some());
    let unknown = call("write_to_file", json!({"TargetFile": "/tmp/x"}));
    assert!(
        f.denial("rexomp_tab", unknown)
            .is_some_and(|reason| reason.contains("cannot tell which files"))
    );
}

#[test]
fn a_workflow_is_refused_to_the_roles_in_the_sandbox() {
    let f = fixture();
    let workflow = || call("run_workflow", json!({"Script": "open('x', 'w')"}));
    for role in ["master", "ask", "setup", "dashboard", "trigger"] {
        assert!(
            f.denial(role, workflow())
                .is_some_and(|reason| reason.contains("run_workflow is refused"))
        );
        assert!(f.denial(role, child(workflow())).is_some());
    }
    assert_eq!(f.denial("rexomp_tab", workflow()), None);
    let worktree = AgyHook {
        unsandboxed: true,
        ..f.agy("trigger", "PreToolUse", workflow())
    };
    assert_eq!(denial(worktree.answer().json), None);
}

#[test]
fn rex_split_is_refused_and_other_tools_pass() {
    let f = fixture();
    let split = run_command("cd x && rex split -- npm run dev");
    assert!(
        f.denial("rexomp_tab", child(split.clone()))
            .is_some_and(|reason| reason.contains("IsDaemon"))
    );
    let mut service = split;
    service["toolCall"]["args"]["IsDaemon"] = json!(true);
    assert!(
        f.denial("rexomp_tab", service).is_some(),
        "judged before it is rewritten"
    );
    for fields in [
        run_command("ls"),
        call("read_file", json!({"Path": "a.txt"})),
        call("invoke_subagent", json!({"Prompt": "x"})),
    ] {
        assert_eq!(f.agy_json("rexomp_tab", "PreToolUse", fields), None);
    }
}

#[test]
fn only_rexomps_own_commands_leave_the_sandbox_whatever_the_model_asked() {
    let f = fixture();
    let bypass = |role: &str, command: &str, asked: Option<bool>| {
        let mut args = json!({"CommandLine": command});
        if let Some(asked) = asked {
            args["BypassSandbox"] = json!(asked);
        }
        f.overwrite(role, args)
    };
    for asked in [None, Some(false), Some(true)] {
        for (command, allowed) in [
            ("rexomp status", true),
            (
                "rexomp memory put a.md --base none <<'EOF'\n$(x); y\nEOF",
                true,
            ),
            ("rexomp status; touch x", false),
            ("npm test", false),
        ] {
            let changed = if asked.unwrap_or(false) == allowed {
                Value::Null
            } else {
                json!({"BypassSandbox": allowed})
            };
            assert_eq!(bypass("master", command, asked), changed, "{command}");
            assert_eq!(bypass("rexomp_tab", command, asked), Value::Null);
        }
    }
    for asked in [json!(true), json!("true"), Value::Null] {
        let mut fields = run_command("touch x");
        fields["toolCall"]["args"]["BypassSandbox"] = asked;
        let answer = f.agy_json("ask", "PreToolUse", child(fields)).unwrap();
        assert_eq!(answer["overwrite"], json!({"BypassSandbox": false}));
    }
}

#[test]
fn a_subagent_agy_would_run_without_hooks_becomes_one_it_runs_with_them() {
    let f = fixture();
    let invoke = |role: &str, kind: &str| {
        let args = json!({"TypeName": kind, "Role": "R", "Prompt": "look"});
        let answer = f.agy_json(role, "PreToolUse", call("invoke_subagent", args));
        answer.map(|answer| answer["overwrite"].clone())
    };
    for role in ["master", "rexomp_tab"] {
        assert_eq!(invoke(role, "self"), None);
        let research = invoke(role, "research").unwrap();
        assert_eq!(research["TypeName"], "self");
        let prompt = research["Prompt"].as_str().unwrap();
        assert!(prompt.starts_with("Research only") && prompt.ends_with("\n\nlook"));
    }
    assert_eq!(invoke("master", "mine"), Some(json!({"TypeName": "self"})));
    assert_eq!(invoke("rexomp_tab", "mine"), None);

    let define = || {
        call(
            "define_subagent",
            json!({"Name": "mine", "EnableWriteTools": true}),
        )
    };
    assert!(
        f.denial("master", define())
            .is_some_and(|reason| reason.contains("TypeName \"self\""))
    );
    assert_eq!(f.denial("rexomp_tab", define()), None);
}

#[test]
fn agys_own_subagents_are_refused_only_when_they_are_off_and_always_in_a_sub() {
    let f = fixture();
    let judge = |role: &str, refusal: Option<&str>, tool: &str| {
        let mut hook = f.agy(role, "PreToolUse", call(tool, json!({"Prompt": "x"})));
        hook.scope.native_refusal = refusal.map(str::to_owned);
        denial(hook.answer().json)
    };
    for tool in ["invoke_subagent", "define_subagent"] {
        assert_eq!(judge("rexomp_tab", None, tool), None);
        assert_eq!(
            judge("ask", Some("use coder"), tool).as_deref(),
            Some("use coder")
        );
        assert_eq!(
            judge("sub", Some(NO_NESTING), tool).as_deref(),
            Some(NO_NESTING)
        );
    }
    assert_eq!(judge("ask", Some("use coder"), "read_file"), None);
}

#[test]
fn a_subs_daemon_command_gets_no_pane() {
    let f = fixture();
    let args = json!({"CommandLine": "npm run dev", "IsDaemon": true});
    let hook = AgyHook {
        unsandboxed: true,
        ..f.agy("sub", "PreToolUse", call("run_command", args))
    };
    assert_eq!(hook.answer().json, None);
}

#[test]
fn a_daemon_command_runs_in_a_service_pane() {
    let f = fixture();
    let service = |role: &str, command: &str, summary: Option<&str>| {
        let mut args = json!({"CommandLine": command, "IsDaemon": true});
        if let Some(summary) = summary {
            args["toolSummary"] = json!(summary);
        }
        f.overwrite(role, args)
    };
    assert_eq!(
        service("rexomp_tab", "npm run dev", Some(" Dev  server ")),
        json!({"CommandLine": "/none/rexomp term --label='Dev server' -- 'npm run dev'"})
    );
    assert_eq!(
        service("rexomp_tab", "cd a && echo 'it' > $X && npm start", None),
        json!({"CommandLine": r"/none/rexomp term --label='cd a && echo' -- 'cd a && echo '\''it'\'' > $X && npm start'"})
    );
    assert_eq!(
        service("master", "npm run dev\nnpm run b", Some("Dev")),
        json!({
            "CommandLine": "/none/rexomp term --label=Dev -- 'npm run dev\nnpm run b'",
            "BypassSandbox": true,
        })
    );
    let args = json!({"CommandLine": "npm run dev", "IsDaemon": false});
    assert_eq!(f.overwrite("rexomp_tab", args), Value::Null);
}

#[test]
fn a_command_that_has_its_pane_or_is_rexomps_own_is_not_rewritten() {
    let f = fixture();
    let heredoc = "rexomp memory put a.md <<'EOF'\ntext\nEOF";
    for command in [
        "rexomp term --label dev -- 'npm run dev'",
        "cd a && rexomp term --label dev -- 'npm run dev'",
        "/none/rexomp term --label=dev -- 'npm run dev'",
        heredoc,
    ] {
        let args = json!({"CommandLine": command, "IsDaemon": true});
        assert_eq!(f.overwrite("rexomp_tab", args), Value::Null, "{command}");
    }
    let args = json!({"CommandLine": heredoc, "IsDaemon": true});
    assert_eq!(f.overwrite("master", args), json!({"BypassSandbox": true}));
}

#[test]
fn only_the_main_agents_status_reaches_the_core() {
    let f = fixture();
    let core = f.listen();
    let sent = |event: &str, fields: Value| {
        f.agy_answer("rexomp_tab", event, fields);
        received(&core)
    };
    let report = |fields: Value| {
        let mut report = json!({"block": BLOCK, "role": "rexomp_tab", "slug": "w1"});
        for (key, value) in fields.as_object().unwrap() {
            report[key] = value.clone();
        }
        Some(report)
    };
    let mut summed = run_command("npm test");
    summed["toolCall"]["args"]["toolSummary"] = json!("Run the tests");
    assert_eq!(
        sent("PreToolUse", summed.clone()),
        report(json!({"activity": "Run the tests"}))
    );
    assert_eq!(
        sent("PreToolUse", run_command("\ncargo  test\necho")),
        report(json!({"activity": "cargo test"}))
    );
    assert_eq!(
        sent("PreToolUse", write("/tmp/x")),
        report(json!({"activity": "write_file"}))
    );
    let idle = report(json!({"state": "idle", "activity": ""}));
    assert_eq!(sent("Stop", stop(false)), idle);
    assert_eq!(sent("Stop", stop(true)), idle);
    assert_eq!(sent("PreToolUse", run_command("rex split")), None);
    // `working` comes from agy through Rex: a report of it would outlive an interrupt.
    assert_eq!(sent("PreInvocation", turn()), None);
    for (event, fields) in [("PreToolUse", summed), ("Stop", stop(false))] {
        assert_eq!(sent(event, child(fields)), None, "a subagent's {event}");
    }
}

#[test]
fn the_main_agents_steps_become_the_work_panes_todo() {
    let f = fixture();
    let core = f.listen();
    let mut done = call(
        "update_steps",
        json!({"steps": [
            {"title": "Read", "status": "done"},
            {"title": "Fix", "status": "in_progress"},
        ]}),
    );
    done["error"] = json!("");
    assert_eq!(f.agy_json("ask", "PostToolUse", done.clone()), None);
    assert_eq!(
        received(&core).unwrap()["todo"],
        json!({"phases": [{"name": "Tasks", "tasks": [
            {"content": "Read", "status": "completed"},
            {"content": "Fix", "status": "in_progress"},
        ]}]})
    );
    f.agy_answer("ask", "PostToolUse", child(done.clone()));
    done["error"] = json!("bad steps");
    f.agy_answer("ask", "PostToolUse", done);
    f.agy_answer("ask", "PostToolUse", call("update_steps", json!({})));
    f.agy_answer("ask", "PostToolUse", run_command("ls"));
    assert_eq!(received(&core), None);
}

#[test]
fn a_turn_gets_the_held_pings_then_releases_them() {
    let f = fixture();
    let tab = InboxTarget::Tab("w1".to_owned());
    for id in ["m1", "m2", "m3"] {
        f.post(&tab, id);
        Inbox::claim_in(&f.dir, &tab, BLOCK, id).unwrap();
    }
    for id in ["m1", "m2"] {
        Inbox::hold_in(&f.dir, &tab, BLOCK, id).unwrap();
    }
    assert_eq!(
        f.agy_json("rexomp_tab", "PreInvocation", child(turn())),
        None
    );
    let later = json!({"invocationNum": 1});
    assert_eq!(f.agy_json("rexomp_tab", "PreInvocation", later), None);
    let hook = f.agy("rexomp_tab", "PreInvocation", turn());
    let answer = hook.answer();
    let given = steps(&answer.json);
    assert_eq!(given.len(), 2, "a claimed ping is the runner's");
    assert!(given[0].starts_with("REXOMP-PING m1 item"));
    assert!(given[1].starts_with("REXOMP-PING m2 item"));
    assert!(answer.holds_pings);
    assert!(!f.is_done(&tab, "m1"), "not before the answer is written");
    hook.scope.release_held();
    assert!(f.is_done(&tab, "m1") && f.is_done(&tab, "m2") && !f.is_done(&tab, "m3"));
    let next = hook.answer();
    assert_eq!(next.json, None);
    assert!(!next.holds_pings);
}

#[test]
fn only_a_turn_of_the_conversation_on_screen_counts_as_the_sessions() {
    let f = fixture();
    let tab = InboxTarget::Tab("w1".to_owned());
    f.post(&tab, "m1");
    Inbox::claim_in(&f.dir, &tab, BLOCK, "m1").unwrap();
    Inbox::hold_in(&f.dir, &tab, BLOCK, "m1").unwrap();
    let core = f.listen();
    let run = |shown: Option<&str>, event: &str, fields: Value| {
        AgyHook {
            shown: shown.map(str::to_owned),
            ..f.agy("rexomp_tab", event, fields)
        }
        .answer()
    };
    let current = || CurrentSession::read(&f.dir, BLOCK).map(|session| session.id);

    // `/btw`, or a message sent to a conversation the user left.
    assert!(!run(Some("other"), "PreInvocation", turn()).holds_pings);
    run(Some("other"), "PreToolUse", run_command("ls"));
    run(Some("other"), "Stop", stop(false));
    assert_eq!(received(&core), None);
    assert_eq!(current(), None);
    let write = write("/state/agy/pkg/x");
    assert!(
        denial(run(Some("other"), "PreToolUse", write).json).is_some(),
        "still guarded"
    );

    run(Some(SESSION), "PreInvocation", child(turn()));
    assert_eq!(current(), None, "a subagent's");
    assert!(run(Some(SESSION), "PreInvocation", turn()).holds_pings);
    assert_eq!(current().as_deref(), Some(SESSION));
}

#[test]
fn without_agys_log_only_a_new_conversation_is_followed() {
    let f = fixture();
    let run = |event: &str, fields: Value| {
        AgyHook {
            shown: None,
            ..f.agy("ask", event, fields)
        }
        .answer();
        CurrentSession::read(&f.dir, BLOCK).map(|session| session.id)
    };
    assert_eq!(run("SessionStart", child(json!({}))), None);
    assert_eq!(run("PreInvocation", turn()), None);
    assert_eq!(run("SessionStart", json!({})).as_deref(), Some(SESSION));
}

#[test]
fn a_conversation_opened_before_the_first_turn_is_the_just_started_one() {
    let f = fixture();
    AgyHook::opening(&f.dir, "first");
    AgyHook::switched(&f.dir, "first", SESSION);
    let given = f.agy_json("rexomp_tab", "PreInvocation", turn());
    assert_eq!(steps(&given), ["reopened"]);
    AgyHook::switched(&f.dir, "first", SESSION);
    assert_eq!(f.agy_json("rexomp_tab", "PreInvocation", turn()), None);
}

#[test]
fn the_first_turn_after_a_start_gets_what_the_session_must_know() {
    let f = fixture();
    let readme = f.dir.memory().join("README.md");
    fs::write(&readme, "- one").unwrap();
    let turn = |role: &str| f.agy_json(role, "PreInvocation", turn());
    let index = "rexomp memory index, updated:\n\n- one";
    AgyHook::opening(&f.dir, SESSION);
    let opened = turn("master");
    let given = steps(&opened);
    assert_eq!(given.len(), 2);
    assert!(given[0].ends_with("\n\nwhat's new"));
    assert_eq!(given[1], index);
    assert_eq!(turn("master"), None);
    fs::write(&readme, "- two").unwrap();
    assert!(steps(&turn("master"))[0].ends_with("- two"));
    assert_eq!(turn("master"), None);

    assert_eq!(turn("rexomp_tab"), None, "not opened again");
    AgyHook::opening(&f.dir, SESSION);
    assert_eq!(steps(&turn("rexomp_tab")), ["reopened"]);
    AgyHook::opening(&f.dir, SESSION);
    assert_eq!(turn("ask"), None);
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
    let end = |role: &str, fields: Value| f.agy_json(role, "Stop", fields);
    f.agy_answer("ask", "PreInvocation", turn());
    fs::write(f.root.join("a.txt"), "agent").unwrap();
    assert_eq!(end("rexomp_tab", stop(false)), None);
    assert_eq!(end("ask", stop(true)), None);
    assert_eq!(end("ask", child(stop(false))), None);
    let mut failed = stop(false);
    failed["terminationReason"] = json!("ERROR");
    assert_eq!(end("ask", failed), None);
    while received(&core).is_some() {}
    let continued = end("ask", stop(false)).unwrap();
    assert_eq!(continued["decision"], "continue");
    assert!(continued["reason"].as_str().unwrap().contains("- a.txt"));
    assert_eq!(received(&core), None, "still working");
    assert_eq!(end("ask", stop(false)), None);
    assert_eq!(received(&core).unwrap()["state"], "idle");
}

#[test]
fn a_subagent_has_a_pane_during_each_of_its_turns() {
    let f = fixture();
    let started = format!("{CHILD}.started");
    let is_open = || f.session_files().path(&started).exists();
    let result = format!(
        "Created the following subagent:\n{{\n  \"conversationId\":  \"{CHILD}\",\n  \"logAbsoluteUri\":  \"file:///x\"\n}}\nThe subagent will send you a message"
    );
    let mut invoked = call(
        "invoke_subagent",
        json!({"TypeName": "self", "Role": "Probe Worker", "Prompt": "x"}),
    );
    invoked["result"] = json!(result);
    f.agy_answer("rexomp_tab", "PostToolUse", invoked);
    assert_eq!(
        f.session_files().read(&format!("{CHILD}.name")).as_deref(),
        Some("Probe Worker")
    );
    for _ in 0..2 {
        f.agy_answer("rexomp_tab", "PreInvocation", child(turn()));
        assert!(is_open());
        f.agy_answer("rexomp_tab", "Stop", stop(false));
        assert!(is_open(), "the main agent's stop is not the subagent's");
        f.agy_answer("rexomp_tab", "Stop", child(stop(false)));
        assert!(!is_open());
    }
    f.agy_answer("rexomp_tab", "PreInvocation", child(turn()));
    AgyHook::end_viewers(&f.dir, SESSION);
    assert!(!is_open());
}

#[test]
fn a_failed_subagent_call_names_nothing() {
    let f = fixture();
    for result in [
        "",
        "error: \"conversationId\": \"../x\"",
        "\"conversationId\"",
    ] {
        let mut invoked = call("invoke_subagent", json!({"Role": "Probe"}));
        invoked["result"] = json!(result);
        assert_eq!(f.agy_json("ask", "PostToolUse", invoked), None);
    }
    assert!(f.session_files().names().is_empty());
}
