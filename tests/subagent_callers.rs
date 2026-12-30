//! What an agent is started with, with and without subagents, on the real binary.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Command;

const STUBS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stubs");
const CODER: &str = "[subagents.coder]\ndescription = \"Writes code\"\nagent = \"codex\"\n";

const TASK: &str = "[subagents.task]\ndescription = \"Fixes \\\"it\\\"\"\nagent = \"omp\"\nmodel = \"a/b\"\neffort = \"high\"\nprompt = \"Be brief.\"\n";

struct Started {
    command: String,
    prompt: String,
    /// The variables only subagents bring.
    vars: Vec<String>,
    /// The files omp's own subagent types are read from, by path.
    types: BTreeMap<String, String>,
}

/// The files of the only folder in `native`; empty without one.
fn types(native: &Path) -> BTreeMap<String, String> {
    let Ok(mut dirs) = fs::read_dir(native) else {
        return BTreeMap::new();
    };
    let dir = dirs.next().unwrap().unwrap().path();
    assert!(dirs.next().is_none());
    ["", "agents"]
        .iter()
        .flat_map(|sub| fs::read_dir(dir.join(sub)).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_file())
        .map(|path| {
            let name = path.strip_prefix(&dir).unwrap().display().to_string();
            (name, fs::read_to_string(path).unwrap())
        })
        .collect()
}

/// Starts an ask agent on omp under `config`.
fn start(config: &str) -> Started {
    let tmp = tempfile::tempdir().unwrap();
    let path = |name: &str| tmp.path().join(name);
    for dir in ["demo/.git", "config/rexomp", "bin", "state/tmp"] {
        fs::create_dir_all(path(dir)).unwrap();
    }
    fs::write(path("config/rexomp/config.toml"), config).unwrap();
    fs::write(path("request.md"), "why").unwrap();
    symlink(format!("{STUBS}/agent"), path("bin/omp")).unwrap();
    let run = |test_agent: Option<&str>| {
        let output = Command::new(env!("CARGO_BIN_EXE_rexomp"))
            .args(["_run-agent", "ask"])
            .arg(path("request.md"))
            .current_dir(path("demo"))
            .env_clear()
            .env(
                "PATH",
                format!("{}:{STUBS}:/bin:/usr/bin", path("bin").display()),
            )
            .env("CALLS", path("calls"))
            .env("HOME", tmp.path())
            .env("XDG_CONFIG_HOME", path("config"))
            .env("REXOMP_STATE", path("state"))
            .env("REX_BLOCK", "b")
            .envs(test_agent.map(|command| ("REXOMP_TEST_AGENT_CMD", command)))
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{errors}");
        String::from_utf8(output.stdout).unwrap()
    };
    run(None);
    let calls = fs::read_to_string(path("calls")).unwrap();
    Started {
        command: calls
            .lines()
            .rfind(|line| line.contains("--append-system-prompt"))
            .unwrap()
            .to_owned(),
        prompt: fs::read_to_string(path("state/prompts/ask.md"))
            .unwrap()
            .replace(&tmp.path().display().to_string(), "/tmp"),
        vars: run(Some("env"))
            .lines()
            .filter(|line| line.starts_with("REXOMP_SUB") || line.starts_with("REXOMP_NATIVE_"))
            .map(str::to_owned)
            .collect(),
        types: types(&path("state/native")),
    }
}

#[test]
fn without_an_enabled_subagent_an_agent_starts_as_if_there_were_none() {
    let plain = start("");
    assert!(plain.vars.is_empty());
    assert!(!plain.prompt.contains("rexomp sub"));
    assert!(!plain.command.contains("only.yml") && plain.types.is_empty());
    for config in [
        "[subagents]\nuse = \"only\"\n".to_owned(),
        format!("[subagents]\nuse = \"off\"\n{CODER}"),
        format!("{CODER}enabled = false\n"),
        format!("{CODER}roles = [\"master\", \"child_tab\"]\n"),
        format!("[subagents.use_by_role]\nask = \"off\"\n{CODER}"),
        format!("[subagents]\nuse = \"off\"\n{TASK}"),
        format!("{TASK}roles = [\"master\"]\n"),
    ] {
        let started = start(&config);
        assert!(started.vars.is_empty(), "{config}");
        assert!(!started.command.contains("only.yml"), "{config}");
        assert_eq!(started.prompt, plain.prompt, "{config}");
        assert!(started.types.is_empty(), "{config}");
    }
}

#[test]
fn each_use_starts_the_agent_with_its_rule() {
    let told = |usage: &str| start(&format!("[subagents]\nuse = \"{usage}\"\n{CODER}"));
    for (usage, rule) in [
        ("prefer", "you MUST hand it to that subagent"),
        ("ask", "Use them only when"),
        ("native", "to the subagents of your own tools"),
    ] {
        let started = told(usage);
        assert!(started.prompt.contains(rule), "{usage}");
        assert!(
            started
                .prompt
                .contains("- `coder` (read-only): Writes code")
        );
        assert_eq!(started.vars, ["REXOMP_SUBAGENTS=1"], "{usage}");
        assert!(!started.command.contains("only.yml"), "{usage}");
    }
    let only = told("only");
    assert!(only.prompt.contains("you MUST hand it to that subagent"));
    assert!(only.command.contains("only.yml"));
    assert_eq!(only.vars.len(), 2);
    assert!(only.vars.iter().any(|var| {
        var.starts_with("REXOMP_NATIVE_REFUSAL=") && var.contains("`coder` (Writes code)")
    }));
}

#[test]
fn only_keeps_native_subagents_when_every_other_is_by_name() {
    let started = start(&format!(
        "[subagents]\nuse = \"only\"\n{CODER}explicit = true\n"
    ));
    assert!(started.prompt.contains("`coder`"));
    assert!(!started.prompt.contains("MUST hand it"));
    assert!(!started.command.contains("only.yml"));
    assert_eq!(started.vars, ["REXOMP_SUBAGENTS=1"]);
}

#[test]
fn a_definition_of_the_callers_own_harness_becomes_one_of_its_types() {
    let started = start(TASK);
    let names: Vec<&str> = started.types.keys().map(String::as_str).collect();
    assert_eq!(names, ["agents/task.md", "package.json", "settings.yml"]);
    let file = &started.types["agents/task.md"];
    assert!(file.contains("\nmodel: \"a/b:high\"\nthinkingLevel: \"high\"\n"));
    assert!(file.contains("You are the subagent `task` of another agent"));
    assert!(
        file.contains("You are read-only"),
        "an ask agent's has its rights"
    );
    assert!(file.contains("\ntools: ") && file.ends_with("Be brief.\n"));
    assert!(!file.contains("{{"));
    assert!(started.command.contains("/state/native/omp-"));
    assert!(started.prompt.contains("Start one with your `task` tool"));
    assert!(!started.prompt.contains("rexomp sub"));
    assert_eq!(
        started.vars,
        [r#"REXOMP_NATIVE_SUBAGENTS={"task":{"model":"a/b","write":false}}"#]
    );
}

#[test]
fn a_mixed_caller_gets_its_type_and_the_pings_of_the_other_one() {
    let started = start(&format!("[subagents]\nuse = \"only\"\n{TASK}{CODER}"));
    assert!(
        started
            .prompt
            .contains("- `task` (native, read-only): Fixes \"it\"")
    );
    assert!(
        started
            .prompt
            .contains("- `coder` (read-only): Writes code")
    );
    assert!(
        !started.command.contains("only.yml"),
        "it would stop `task` too"
    );
    let mut names: Vec<&str> = started
        .vars
        .iter()
        .filter_map(|var| var.split('=').next())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "REXOMP_NATIVE_REFUSAL",
            "REXOMP_NATIVE_SUBAGENTS",
            "REXOMP_SUBAGENTS"
        ]
    );
}

#[test]
fn a_definition_omp_cannot_keep_stays_a_sub() {
    for config in [
        TASK.replace("a/b", "@unknown"),
        TASK.replace("high", "ultra"),
        TASK.replace("[subagents.task]", "[subagents.main]"),
    ] {
        let started = start(&config);
        assert!(started.types.is_empty(), "{config}");
        assert!(started.prompt.contains("rexomp sub <name>"), "{config}");
        assert_eq!(started.vars, ["REXOMP_SUBAGENTS=1"], "{config}");
    }
}
