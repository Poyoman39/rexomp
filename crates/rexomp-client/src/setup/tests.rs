use std::fs;
use std::path::Path;
use std::time::Duration;

use rexomp_config::scripts::{ProjectScripts, ScriptName};
use rexomp_config::{Loader, Project, Sources};
use rexomp_exec::{Cmd, ExecError, Output, Runner, System};

use super::{DeployContract, Detect, DetectInput, ScriptTrial};

/// git and omp as detection sees them.
struct Fixture;

impl Runner for Fixture {
    fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
        let stdout = match cmd.program().to_str() {
            Some("git") => ".env.example\n".to_owned(),
            Some("omp") => r#"{"value": {"default": "a/b", "rexomp-worker": "a/c"}}"#.to_owned(),
            _ => String::new(),
        };
        Ok(Output {
            code: 0,
            stdout,
            stderr: String::new(),
        })
    }
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn detects_eclips_settings_zed_tasks_package_files_env_files_and_roles() {
    let tmp = tempfile::tempdir().unwrap();
    let (root, config_home) = (tmp.path().join("demo"), tmp.path().join("config"));
    write(
        &config_home.join("eclips/config"),
        "# eclips\nuser_name=Jonas\nlanguage = French\n",
    );
    write(
        &config_home.join("eclips/projects/demo/init.sh"),
        "npm ci\n",
    );
    write(
        &config_home.join("eclips/projects/demo/deploy.sh"),
        "echo {}\n",
    );
    write(
        &config_home.join("rexomp/projects/demo/deploy.sh"),
        "echo {}\n",
    );
    write(
        &root.join(".zed/tasks.json"),
        r#"[ // comments are allowed
          { "label": "install", "command": "pnpm", "args": ["install"], "hooks": ["create_worktree"] },
          { "label": "dev", "command": "pnpm dev" },
        ]"#,
    );
    write(&root.join("pnpm-lock.yaml"), "");
    write(&root.join(".env"), "A=1");
    write(&root.join(".env.example"), "A=");
    let sources = Sources {
        config_home: config_home.clone(),
        home: None,
        project: Some(Project {
            root: root.clone(),
            name: "demo".to_owned(),
        }),
        env: Vec::new(),
    };
    let config = Loader::default()
        .load(&sources, Duration::from_secs(5))
        .config;
    let scripts = ProjectScripts::new(&sources).unwrap();
    let detected = Detect::run(&DetectInput {
        project: "demo",
        root: &root,
        config: &config,
        config_home: &config_home,
        scripts: &scripts,
        runner: &Fixture,
        deadline: Duration::from_secs(1),
    });
    assert_eq!(detected.rexomp.user_name, "the user");
    let present: Vec<_> = detected
        .rexomp
        .scripts
        .iter()
        .filter(|s| s.present)
        .map(|s| s.name)
        .collect();
    assert_eq!(present, ["deploy"]);
    let eclips = detected.eclips.unwrap();
    assert_eq!(
        (eclips.user_name.as_deref(), eclips.language.as_deref()),
        (Some("Jonas"), Some("French"))
    );
    let eclips_scripts: Vec<_> = eclips
        .scripts
        .iter()
        .map(|s| (s.name, s.same_as_rexomp))
        .collect();
    assert_eq!(eclips_scripts, [("init", false), ("deploy", true)]);
    assert_eq!(detected.zed_create_worktree.len(), 1);
    assert_eq!(detected.zed_create_worktree[0].args, ["install"]);
    assert_eq!(
        detected.package_managers[0].install,
        "pnpm install --frozen-lockfile"
    );
    assert_eq!(detected.env_files, [".env"]);
    let roles: Vec<_> = detected
        .omp_roles
        .unwrap()
        .iter()
        .filter(|r| r.present)
        .map(|r| r.role)
        .collect();
    assert_eq!(roles, ["rexomp-worker"]);
}

#[test]
fn the_deploy_contract_accepts_the_eclips_example_and_names_each_problem() {
    let good = r#"{
      "prod": { "sha": "abc1234", "deployedAt": "2026-01-31T14:42:49Z" },
      "ahead": 12,
      "pending": [{ "pr": 123, "title": "Add dark mode", "ci": "ok", "todos": [] }],
      "deployed": [{ "pr": 120, "title": "New billing table", "todos": [
        { "id": "120:migration:x", "kind": "migration", "text": "run migration" } ] }]
    }"#;
    assert!(DeployContract::check(good).is_empty());
    let bad = r#"{"prod": {"sha": 1}, "ahead": -1, "pending": [{"pr": "x", "title": "t", "ci": "green", "todos": []}],
      "deployed": [{"pr": 1, "title": "t", "todos": [{"id": "a", "kind": "deploy", "text": "x"}]}]}"#;
    let problems = DeployContract::check(bad);
    for expected in [
        "prod.sha",
        "prod.deployedAt",
        "ahead",
        "pending[0].pr",
        "pending[0].ci",
        "deployed[0].todos[0].kind",
    ] {
        assert!(
            problems.iter().any(|p| p.starts_with(expected)),
            "{expected} in {problems:?}"
        );
    }
    assert_eq!(DeployContract::check("not json").len(), 1);
}

#[test]
fn an_init_trial_runs_in_a_throwaway_worktree_that_is_removed_after() {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap().join("demo");
    fs::create_dir_all(&root).unwrap();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    git(&["init", "-q", "-b", "main"]);
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "init",
    ]);
    let scripts = ProjectScripts::at(tmp.path().join("scripts"));
    scripts
        .file(ScriptName::Init)
        .write("#!/bin/sh\necho \"in $REXOMP_WORKTREE_PATH from $ECLIPS_ROOT_PATH\"\necho oops >&2\nexit 3\n", true)
        .unwrap();
    let script = scripts.file(ScriptName::Init).file().to_path_buf();
    let trial = ScriptTrial {
        project: "demo",
        root: &root,
        script: &script,
        deadline: Duration::from_secs(10),
        git_deadline: Duration::from_secs(10),
    };
    let mut lines = Vec::new();
    let result = trial
        .init(&System, false, &mut |line| lines.push(line.to_owned()))
        .unwrap();
    assert_eq!(result.code, Some(3));
    assert!(lines.iter().any(
        |l| l.contains("rexomp-init-test") && l.ends_with(&format!("from {}", root.display()))
    ));
    assert!(lines.contains(&"oops".to_owned()));
    assert_eq!(git(&["worktree", "list"]).lines().count(), 1);
    assert!(result.kept.is_none());
}
