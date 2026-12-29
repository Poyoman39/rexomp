//! What an agent is started with, with and without subagents, on the real binary.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;

const STUBS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stubs");
const CODER: &str = "[subagents.coder]\ndescription = \"Writes code\"\nagent = \"codex\"\n";

struct Started {
    command: String,
    prompt: String,
    /// The variables only subagents bring.
    vars: Vec<String>,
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
            .filter(|line| {
                line.starts_with("REXOMP_SUB") || line.starts_with("REXOMP_NATIVE_REFUSAL")
            })
            .map(str::to_owned)
            .collect(),
    }
}

#[test]
fn without_an_enabled_subagent_an_agent_starts_as_if_there_were_none() {
    let plain = start("");
    assert!(plain.vars.is_empty());
    assert!(!plain.prompt.contains("rexomp sub"));
    assert!(!plain.command.contains("only.yml"));
    for config in [
        "[subagents]\nuse = \"only\"\n".to_owned(),
        format!("[subagents]\nuse = \"off\"\n{CODER}"),
        format!("{CODER}enabled = false\n"),
        format!("{CODER}roles = [\"master\", \"child_tab\"]\n"),
        format!("[subagents.use_by_role]\nask = \"off\"\n{CODER}"),
    ] {
        let started = start(&config);
        assert!(started.vars.is_empty(), "{config}");
        assert!(!started.command.contains("only.yml"), "{config}");
        assert_eq!(started.prompt, plain.prompt, "{config}");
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
