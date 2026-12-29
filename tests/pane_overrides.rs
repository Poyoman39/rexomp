//! The `REXOMP_<SECTION>__<KEY>` overrides every new pane gets, on the real binary with stub programs on
//! its PATH. Each pane is run with exactly the environment its command gives it.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use tempfile::TempDir;

const STUBS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stubs");
/// What the panes run, in place of rexomp.
const BIN: &str = "/usr/bin/true";
const IN_PLACE: (&str, &str) = ("REXOMP_SPAWN__WORKTREE", "false");
const FULL_ACCESS: (&str, &str) = ("REXOMP_AGENTS__CODEX__SANDBOX", "danger-full-access");
const CONFIG: &str = "agent.kind = \"claude\"\n\
    [subagents.coder]\ndescription = \"Writes code\"\nagent = \"claude\"\n";
/// Prints the environment of the agent a pane runs.
const PRINT: (&str, &str) = ("REXOMP_TEST_AGENT_CMD", "env");

type Vars = Vec<(String, String)>;

/// A pane's command: the variables it sets, then rexomp's arguments.
struct Pane {
    vars: Vars,
    args: Vec<String>,
}

impl Pane {
    fn parse(words: impl Iterator<Item = String>) -> Pane {
        let words: Vec<String> = words.skip_while(|word| word != "env").skip(1).collect();
        let bin = words.iter().position(|word| word == BIN).unwrap();
        Pane {
            vars: to_vars(words[..bin].iter().map(String::as_str)),
            args: words[bin + 1..].to_vec(),
        }
    }

    fn overrides(&self) -> Vec<(&str, &str)> {
        self.vars
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .filter(|(key, _)| key.contains("__"))
            .collect()
    }
}

fn to_vars<'a>(lines: impl Iterator<Item = &'a str>) -> Vars {
    lines
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect()
}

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
        symlink(format!("{STUBS}/agent"), project.path("bin/claude")).unwrap();
        fs::write(project.path("config/rexomp/config.toml"), CONFIG).unwrap();
        fs::write(project.path("brief.md"), "# Brief\n").unwrap();
        project
    }

    /// Has `rex` show `block` alone in its window, with room for a pane beside it.
    fn lay_out(&self, block: &str) {
        let layout = json!({"rect": [0, 0, 1, 1], "block_id": block});
        let layer = json!({"kind": "tiled", "layout": layout, "blocks": [{"block_id": block}]});
        let view = json!({"windows": [{"window_id": "w", "layers": [layer]}]});
        let rex = self.path("bin/rex");
        let script = format!(
            "#!/bin/sh\ncase \"$3 $7\" in\n*session.view) echo '{view}' ;;\n\
             split*) echo \"rex $*\" >> \"$CALLS\"; echo '{{\"block_ids\":[\"b8\"]}}' ;;\n\
             *) exec {STUBS}/rex \"$@\" ;;\nesac\n"
        );
        fs::write(&rex, script).unwrap();
        fs::set_permissions(&rex, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn path(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }

    /// The environment of the user's shell, in the block `block`.
    fn shell(&self, block: &str, overrides: &[(&str, &str)]) -> Vars {
        let text = |path: PathBuf| path.display().to_string();
        let bin = format!("{}:{STUBS}:/bin:/usr/bin", text(self.path("bin")));
        [
            ("PATH", bin),
            ("HOME", text(self.tmp.path().to_owned())),
            ("XDG_CONFIG_HOME", text(self.path("config"))),
            ("REXOMP_STATE", text(self.path("state"))),
            ("REXOMP_BIN", BIN.to_owned()),
            ("REX_BLOCK", block.to_owned()),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .chain(
            overrides
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned())),
        )
        .collect()
    }

    /// Runs rexomp with `vars` and nothing else, but for what the stubs read.
    fn run(&self, args: &[&str], vars: &Vars, stubs: &[(&str, &str)]) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_rexomp"))
            .args(args)
            .current_dir(self.path("demo"))
            .env_clear()
            .envs(vars.iter().map(|(key, value)| (key, value)))
            .env("CALLS", self.path("calls"))
            .envs(stubs.iter().copied())
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{args:?}: {errors}");
        String::from_utf8(output.stdout).unwrap()
    }

    /// Runs `pane` in `block` and returns the environment its agent has.
    fn enter(&self, pane: &Pane, block: &str) -> Vars {
        let mut vars = pane.vars.clone();
        vars.push(("REX_BLOCK".to_owned(), block.to_owned()));
        let args: Vec<&str> = pane.args.iter().map(String::as_str).collect();
        to_vars(self.run(&args, &vars, &[PRINT]).lines())
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.path("calls")).unwrap_or_default()
    }

    /// The tab or session opened last.
    fn opened(&self) -> Pane {
        let calls = self.calls();
        let run = format!(" {BIN} ");
        let line = calls.lines().rfind(|line| line.contains(&run)).unwrap();
        Pane::parse(line.split_whitespace().map(str::to_owned))
    }

    /// The detached block opened last.
    fn opened_block(&self) -> Pane {
        let calls = self.calls();
        let line = calls
            .lines()
            .rfind(|line| line.contains("session.new_block") && line.contains("_sub"))
            .unwrap();
        let payload = &line[line.find('{').unwrap()..];
        let payload: Value = serde_json::Deserializer::from_str(payload)
            .into_iter()
            .next()
            .unwrap()
            .unwrap();
        Pane::parse(words(&payload["options"]["command"]))
    }

    fn spawn(&self, slug: &str, vars: &Vars, flags: &[&str]) -> Pane {
        let brief = self.path("brief.md").display().to_string();
        let args = [&["spawn", slug, "--brief", &brief], flags].concat();
        let said = self.run(&args, vars, &[]);
        assert!(said.contains("in the main checkout"), "{said}");
        self.opened()
    }
}

fn words(argv: &Value) -> impl Iterator<Item = String> {
    let words: Vec<String> = serde_json::from_value(argv.clone()).unwrap();
    words.into_iter()
}

/// The commands of the panes the layout opened.
fn handed_over(dir: &Path) -> Vec<Pane> {
    fs::read_dir(dir)
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .map(|text| serde_json::from_str::<Value>(&text).unwrap())
        .map(|spec| Pane::parse(words(&spec["argv"])))
        .collect()
}

#[test]
fn a_tab_and_its_child_and_a_respawn_get_the_overrides_but_not_the_sandbox() {
    let project = Project::new();
    let shell = project.shell("b", &[IN_PLACE, FULL_ACCESS]);
    let tab = project.spawn("top", &shell, &[]);
    assert_eq!(tab.overrides(), [IN_PLACE]);

    let agent = project.enter(&tab, "b2");
    let child = project.spawn("kid", &agent, &["--parent", "--yes"]);
    assert_eq!(child.overrides(), [IN_PLACE]);

    // Nothing is recorded: a respawn takes those of whoever runs it.
    let respawn = |overrides: &[(&str, &str)]| {
        let shell = project.shell("b", overrides);
        project.run(&["respawn", "top"], &shell, &[("GONE", "b2")]);
        project.opened()
    };
    assert_eq!(respawn(&[IN_PLACE]).overrides(), [IN_PLACE]);
    assert_eq!(respawn(&[]).overrides(), []);
}

#[test]
fn a_sub_and_a_dashboard_pane_get_the_overrides_but_not_the_sandbox() {
    let project = Project::new();
    let tab = json!({
        "slug": "x", "type": "Fix", "title": "x", "branch": "", "base": "",
        "worktree": project.path("demo"), "links": [], "created_at": 1, "in_place": true,
        "location_policy": "none", "prepared": false, "status": "active", "tab": "open",
        "spawned_by": "01MAYTFX6YAASK48KPPXY9F4TP", "block": "b1", "agent": "claude",
    });
    let doc = json!({"schema": 2, "seq": 1, "rexomp_tabs": [tab]});
    fs::write(project.path("state/rexomp-tabs.json"), doc.to_string()).unwrap();

    project.lay_out("b1");

    let shell = project.shell("b1", &[IN_PLACE, FULL_ACCESS]);
    project.run(&["sub", "coder", "fix it"], &shell, &[]);
    assert_eq!(project.opened_block().overrides(), [IN_PLACE]);

    project.run(&["dashboard", "show"], &shell, &[]);
    let panes = handed_over(&project.path("state/handoff"));
    assert!(panes.iter().any(|pane| pane.args[0] == "dashboard"));
    for pane in panes.into_iter().chain([project.opened()]) {
        assert_eq!(pane.overrides(), [IN_PLACE], "{:?}", pane.args);
    }
}

#[test]
fn outside_rex_the_master_s_session_gets_the_overrides() {
    let project = Project::new();
    project.run(&[], &project.shell("", &[IN_PLACE, FULL_ACCESS]), &[]);
    let master = project.opened();
    assert_eq!(master.args[0], "master");
    assert_eq!(master.overrides(), [IN_PLACE]);
    let agent = project.enter(&master, "b");
    assert_eq!(project.spawn("top", &agent, &[]).overrides(), [IN_PLACE]);
}

#[test]
fn without_an_override_a_pane_s_command_is_the_fixed_list() {
    let project = Project::new();
    project.run(&[], &project.shell("", &[]), &[]);
    let vars = project.opened().vars;
    let names: Vec<&str> = vars.iter().map(|(key, _)| key.as_str()).collect();
    assert_eq!(names, ["PATH", "HOME", "XDG_CONFIG_HOME", "REXOMP_STATE"]);
}
