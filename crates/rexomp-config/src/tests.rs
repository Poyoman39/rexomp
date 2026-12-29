use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::*;

#[derive(Default)]
struct MemFiles {
    files: HashMap<PathBuf, String>,
    links: HashMap<PathBuf, PathBuf>,
    denied: Vec<PathBuf>,
}

impl MemFiles {
    fn with(mut self, path: &str, text: &str) -> MemFiles {
        self.files.insert(PathBuf::from(path), text.to_owned());
        self
    }
}

impl Files for MemFiles {
    fn read(&self, path: &Path) -> io::Result<String> {
        if self.denied.iter().any(|denied| denied == path) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.files
            .get(path)
            .cloned()
            .ok_or_else(|| io::ErrorKind::NotFound.into())
    }

    fn canonical(&self, path: &Path) -> PathBuf {
        self.links
            .get(path)
            .cloned()
            .unwrap_or_else(|| path.to_path_buf())
    }
}

const GLOBAL: &str = "/home/u/.config/rexomp/config.toml";
const PROJECT_DIR: &str = "/home/u/.config/rexomp/projects/app/config.toml";
const REPO_DIR: &str = "/code/app/.rexomp/config.toml";
/// rexomp 0.x's repo file: ignored.
const REPO: &str = "/code/app/.rexomp.toml";

fn sources(env: &[(&str, &str)]) -> Sources {
    Sources {
        config_home: PathBuf::from("/home/u/.config"),
        home: Some(PathBuf::from("/home/u")),
        project: Some(Project {
            root: PathBuf::from("/code/app"),
            name: "app".to_owned(),
        }),
        env: env
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
    }
}

fn load(files: &MemFiles, env: &[(&str, &str)]) -> Loaded {
    build(&sources(env), files, &mut HashMap::new())
}

fn origin(loaded: &Loaded, path: &[&str]) -> String {
    get(loaded.config.tree(), path)
        .map(|node| node.origin.to_string())
        .unwrap_or_default()
}

fn messages(loaded: &Loaded, severity: Severity) -> Vec<String> {
    loaded
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == severity)
        .map(ToString::to_string)
        .collect()
}

#[test]
fn defaults_alone_are_valid_and_feed_every_view() {
    let loaded = load(&MemFiles::default(), &[]);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let config = &loaded.config;
    assert_eq!(config.user().name, "the user");
    assert_eq!(config.user().language, "English");
    assert_eq!(config.models().rexomp_tab, "@rexomp-tab");
    assert_eq!(config.branch_template(), "{slug}");
    assert_eq!(config.editor(), "");
    assert_eq!(config.location(), Location::Auto);
    assert_eq!(config.timeouts().rex, Duration::from_secs(3));
    assert_eq!(config.timeouts().git_worktree, Duration::from_secs(60));
    assert!(config.auto_update());
    assert!(config.spawn_worktree());
    assert_eq!(origin(&loaded, &["user", "name"]), "default");
    assert!(
        loaded.layers[1..]
            .iter()
            .all(|status| status.state == LayerState::Missing)
    );
}

#[test]
fn the_project_turns_spawn_worktrees_off() {
    let files = MemFiles::default().with(PROJECT_DIR, "[spawn]\nworktree = false\n");
    let loaded = load(&files, &[]);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    assert!(!loaded.config.spawn_worktree());
}

#[test]
fn auto_update_is_turned_off_by_the_file_or_the_env() {
    let files = MemFiles::default().with(GLOBAL, "[update]\nauto = false\n");
    assert!(!load(&files, &[]).config.auto_update());
    let env = load(&MemFiles::default(), &[("REXOMP_UPDATE__AUTO", "false")]);
    assert!(env.diagnostics.is_empty(), "{:?}", env.diagnostics);
    assert!(!env.config.auto_update());
}

#[test]
fn later_layers_win_record_their_origin_and_the_repo_file_is_ignored() {
    let files = MemFiles::default()
        .with(
            GLOBAL,
            "[user]\nname = \"global\"\nlanguage = \"French\"\n\n[projects.\"/code/app\"]\nuser.name = \"table\"\n",
        )
        .with(PROJECT_DIR, "[models]\nrexomp_tab = \"dir\"\nask = \"dir\"\n")
        .with(REPO, "[models]\nrexomp_tab = \"repo\"\nask = \"repo\"\n")
        .with("/code/app/.rexomp.local.toml", "models.ask = \"local\"\n");
    let loaded = load(&files, &[("REXOMP_MODELS__MASTER", "env")]);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let config = &loaded.config;
    assert_eq!(config.user().name, "table");
    assert_eq!(config.user().language, "French");
    assert_eq!(
        config.models(),
        Models {
            master: "env".into(),
            rexomp_tab: "dir".into(),
            child_tab: "dir".into(),
            ask: "dir".into(),
            setup: "@rexomp-setup".into(),
            dashboard: "@rexomp-dashboard".into(),
            trigger: "@rexomp-trigger".into(),
        }
    );
    assert_eq!(origin(&loaded, &["user", "name"]), format!("{GLOBAL}:6:13"));
    assert_eq!(
        origin(&loaded, &["user", "language"]),
        format!("{GLOBAL}:3:12")
    );
    assert_eq!(
        origin(&loaded, &["models", "ask"]),
        format!("{PROJECT_DIR}:3:7")
    );
    assert_eq!(
        origin(&loaded, &["models", "master"]),
        "env REXOMP_MODELS__MASTER"
    );
}

#[test]
fn the_repo_layer_is_the_lowest_file_layer_and_deep_merges() {
    let files = MemFiles::default()
        .with(
            REPO_DIR,
            "[user]\nname = \"repo\"\nlanguage = \"German\"\n[models]\nrexomp_tab = \"repo\"\nask = \"repo\"\nsetup = \"repo\"\nmaster = \"repo\"\n",
        )
        .with(
            GLOBAL,
            "[user]\nname = \"global\"\n[models]\nrexomp_tab = \"global\"\nask = \"global\"\nsetup = \"global\"\n\n[projects.\"/code/app\"]\nmodels.ask = \"table\"\nmodels.setup = \"table\"\n",
        )
        .with(PROJECT_DIR, "[models]\nsetup = \"dir\"\nmaster = \"dir\"\n");
    let loaded = load(&files, &[("REXOMP_MODELS__MASTER", "env")]);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let config = &loaded.config;
    assert_eq!(config.user().name, "global");
    assert_eq!(config.user().language, "German");
    assert_eq!(config.models().rexomp_tab, "global");
    assert_eq!(config.models().ask, "table");
    assert_eq!(config.models().setup, "dir");
    assert_eq!(config.models().master, "env");
    assert_eq!(
        origin(&loaded, &["user", "language"]),
        format!("{REPO_DIR}:3:12")
    );
}

#[test]
fn project_tables_apply_only_to_their_project_and_resolve_home_and_links() {
    let files = MemFiles {
        links: HashMap::from([(
            PathBuf::from("/home/u/app-link"),
            PathBuf::from("/code/app"),
        )]),
        ..MemFiles::default()
    }
    .with(
        GLOBAL,
        r#"
[projects."/code/other".user]
name = "other"
[projects."~/app-link".models]
rexomp_tab = "linked"
[projects."/code/app".models]
ask = "direct"
"#,
    );
    let loaded = load(&files, &[]);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let config = &loaded.config;
    assert_eq!(config.user().name, "the user");
    assert_eq!(config.models().rexomp_tab, "linked");
    assert_eq!(config.models().ask, "direct");
    assert_eq!(config.models().master, "@rexomp");
}

#[test]
fn arrays_replace_instead_of_appending() {
    let files = MemFiles::default()
        .with(GLOBAL, "plugins.enabled = [\"scripts\", \"usage\"]\n")
        .with(PROJECT_DIR, "plugins.enabled = [\"zed\"]\n");
    let loaded = load(&files, &[]);
    assert_eq!(
        get(loaded.config.tree(), &["plugins", "enabled"]).map(|node| &node.value),
        Some(&Value::Array(vec![Value::String("zed".into())]))
    );
}

#[test]
fn invalid_values_are_located_and_fall_back_to_the_lower_layer() {
    let files = MemFiles::default()
        .with(GLOBAL, "[user]\nname = \"Jonas\"\n")
        .with(
            PROJECT_DIR,
            "user.name = 42\nworktree.location = \"far\"\ntimeouts.rex_ms = 0\nmodels.ask = \"ok\"\n",
        );
    let loaded = load(&files, &[]);
    assert_eq!(
        messages(&loaded, Severity::Error),
        [
            format!(
                "{PROJECT_DIR}:1:13: error: `user.name`: expected a string, found 42; value ignored"
            ),
            format!(
                "{PROJECT_DIR}:2:21: error: `worktree.location`: expected one of auto, sibling, zed, found \"far\"; value ignored"
            ),
            format!(
                "{PROJECT_DIR}:3:19: error: `timeouts.rex_ms`: expected an integer from 1 to 600000, found 0; value ignored"
            ),
        ]
    );
    let config = &loaded.config;
    assert_eq!(config.user().name, "Jonas");
    assert_eq!(config.location(), Location::Auto);
    assert_eq!(config.timeouts().rex, Duration::from_secs(3));
    assert_eq!(config.models().ask, "ok");
}

#[test]
fn claude_models_and_effort_are_read_by_role_and_an_unknown_effort_is_refused() {
    let files = MemFiles::default().with(
        GLOBAL,
        "agent.kind = \"claude\"\n[agents.claude.models]\nmaster = \"opus\"\n[agents.claude.effort]\nmaster = \"xhigh\"\nask = \"huge\"\n",
    );
    let loaded = load(&files, &[]);
    assert_eq!(
        messages(&loaded, Severity::Error),
        [format!(
            "{GLOBAL}:6:7: error: `agents.claude.effort.ask`: expected one of low, medium, high, xhigh, max, found \"huge\"; value ignored"
        )]
    );
    let config = &loaded.config;
    assert_eq!(config.agent("master").unwrap().name, "claude");
    assert_eq!(
        config.agent_model("claude", "master").as_deref(),
        Some("opus")
    );
    assert_eq!(
        config.agent_effort("claude", "master").as_deref(),
        Some("xhigh")
    );
    assert_eq!(config.agent_model("claude", "ask"), None);
    assert_eq!(config.agent_effort("claude", "ask"), None);
}

#[test]
fn codex_settings_are_read_by_role_and_its_sandbox_defaults_to_the_worktree() {
    let loaded = load(&MemFiles::default(), &[]);
    assert_eq!(loaded.config.codex_sandbox(), "workspace-write");
    let files = MemFiles::default().with(
        GLOBAL,
        "agent.kind = \"codex\"\n[agents.codex]\nsandbox = \"danger-full-access\"\n[agents.codex.models]\nmaster = \"gpt-5.5\"\n[agents.codex.effort]\nrexomp_tab = \"minimal\"\n",
    );
    let loaded = load(&files, &[]);
    assert!(messages(&loaded, Severity::Error).is_empty());
    let config = &loaded.config;
    assert_eq!(config.agent("master").unwrap().name, "codex");
    assert_eq!(config.codex_sandbox(), "danger-full-access");
    assert_eq!(
        config.agent_model("codex", "master").as_deref(),
        Some("gpt-5.5")
    );
    assert_eq!(
        config.agent_effort("codex", "rexomp_tab").as_deref(),
        Some("minimal")
    );
    assert_eq!(config.agent_model("claude", "master"), None);
    assert_eq!(config.agent_model("omp", "master"), None);
    let files = MemFiles::default().with(GLOBAL, "agents.codex.sandbox = \"read-only\"\n");
    let loaded = load(&files, &[]);
    assert_eq!(messages(&loaded, Severity::Error).len(), 1);
    assert_eq!(loaded.config.codex_sandbox(), "workspace-write");
}

#[test]
fn agy_settings_are_read_by_role_and_refuse_an_effort_agy_does_not_take() {
    let files = MemFiles::default().with(
        GLOBAL,
        "agent.kind = \"agy\"\n[agents.agy.models]\nmaster = \"gemini-x\"\n[agents.agy.effort]\nask = \"none\"\n",
    );
    let loaded = load(&files, &[]);
    assert!(messages(&loaded, Severity::Error).is_empty());
    let config = &loaded.config;
    assert_eq!(config.agent("master").unwrap().name, "agy");
    assert_eq!(
        config.agent_model("agy", "master").as_deref(),
        Some("gemini-x")
    );
    assert_eq!(config.agent_effort("agy", "ask").as_deref(), Some("none"));
    assert_eq!(config.agent_model("codex", "master"), None);
    let files = MemFiles::default().with(GLOBAL, "agents.agy.effort.ask = \"ultra\"\n");
    let loaded = load(&files, &[]);
    assert_eq!(messages(&loaded, Severity::Error).len(), 1);
    assert_eq!(loaded.config.agent_effort("agy", "ask"), None);
}

#[test]
fn a_role_s_agent_is_its_own_key_else_the_kind() {
    let files = MemFiles::default().with(
        GLOBAL,
        "[agent]\nkind = \"omp\"\nask = \"agy\"\ntrigger = \"codex\"\n",
    );
    let loaded = load(&files, &[]);
    assert!(messages(&loaded, Severity::Error).is_empty());
    let agent = |role: &str| {
        let setting = loaded.config.agent(role).unwrap();
        (setting.key, setting.name)
    };
    let pair = |key: &str, name: &str| (key.to_owned(), name.to_owned());
    assert_eq!(agent("ask"), pair("agent.ask", "agy"));
    assert_eq!(agent("trigger"), pair("agent.trigger", "codex"));
    assert_eq!(agent("rexomp_tab"), pair("agent.kind", "omp"));
    assert_eq!(load(&MemFiles::default(), &[]).config.agent("ask"), None);
}

#[test]
fn a_child_tab_s_settings_fall_back_to_the_rexomp_tabs_whatever_the_layer() {
    let read = |global: &str, project: &str| {
        let files = MemFiles::default()
            .with(GLOBAL, global)
            .with(PROJECT_DIR, project);
        let loaded = load(&files, &[]);
        assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
        let config = &loaded.config;
        let agent = config.agent("child_tab").unwrap();
        (
            agent.key,
            agent.project,
            [
                Some(agent.name),
                config.agent_model("claude", "child_tab"),
                config.agent_effort("claude", "child_tab"),
                Some(config.models().child_tab),
            ],
            config.subagents().usage_for("child_tab"),
        )
    };
    let values = |values: [&str; 4]| values.map(|value| Some(value.to_owned()));
    let kind = "agent.kind = \"agy\"\nsubagents.use = \"ask\"\n";
    let tab = "agent.rexomp_tab = \"codex\"\nagents.claude.models.rexomp_tab = \"opus\"\nagents.claude.effort.rexomp_tab = \"low\"\nmodels.rexomp_tab = \"@tab\"\nsubagents.use_by_role.rexomp_tab = \"only\"\n";
    let child = "agent.child_tab = \"omp\"\nagents.claude.models.child_tab = \"sonnet\"\nagents.claude.effort.child_tab = \"high\"\nmodels.child_tab = \"x/y:high\"\nsubagents.use_by_role.child_tab = \"native\"\n";

    assert_eq!(
        read(kind, ""),
        (
            "agent.kind".to_owned(),
            false,
            [
                Some("agy".to_owned()),
                None,
                None,
                Some("@rexomp-tab".to_owned())
            ],
            SubagentUse::Ask
        )
    );
    let from_tab = values(["codex", "opus", "low", "@tab"]);
    for (global, project, in_project) in [
        (&format!("{kind}{tab}"), "", false),
        (&kind.to_owned(), tab, true),
    ] {
        assert_eq!(
            read(global, project),
            (
                "agent.rexomp_tab".to_owned(),
                in_project,
                from_tab.clone(),
                SubagentUse::Only
            )
        );
    }
    // The child's own key wins even over a rexompTab key of a higher layer.
    let from_child = values(["omp", "sonnet", "high", "x/y:high"]);
    for (global, project, in_project) in [
        (format!("{kind}{tab}{child}"), String::new(), false),
        (child.to_owned(), format!("{kind}{tab}"), false),
        (format!("{kind}{tab}"), child.to_owned(), true),
    ] {
        assert_eq!(
            read(&global, &project),
            (
                "agent.child_tab".to_owned(),
                in_project,
                from_child.clone(),
                SubagentUse::Native
            )
        );
    }

    let files = MemFiles::default().with(GLOBAL, &format!("{kind}{child}"));
    let loaded = load(&files, &[]);
    assert_eq!(loaded.config.agent("rexomp_tab").unwrap().name, "agy");
    assert_eq!(loaded.config.agent_model("claude", "rexomp_tab"), None);
    assert_eq!(loaded.config.models().rexomp_tab, "@rexomp-tab");
    assert_eq!(
        loaded.config.subagents().usage_for("rexomp_tab"),
        SubagentUse::Ask
    );
}

#[test]
fn the_removed_command_agent_is_reported_and_kept_for_the_launch_to_refuse() {
    let files = MemFiles::default().with(
        GLOBAL,
        "user.name = \"Jonas\"\nagent.kind = \"command\"\n[agents.command]\nargv = [\"gemini\"]\n",
    );
    let loaded = load(&files, &[]);
    assert_eq!(
        messages(&loaded, Severity::Error),
        [format!(
            "{GLOBAL}:2:14: error: `agent.kind`: expected one of omp, claude, codex, agy, found \"command\" (removed in rexomp 1.60.0); no agent starts from it"
        )]
    );
    assert_eq!(
        messages(&loaded, Severity::Warning),
        [format!(
            "{GLOBAL}:3:9: warning: `agents.command`: the `command` agent was removed in rexomp 1.60.0, ignored"
        )]
    );
    assert_eq!(loaded.config.agent("master").unwrap().name, "command");
    assert_eq!(loaded.config.user().name, "Jonas");
}

const CODER: &str =
    "[subagents.coder]\ndescription = \"Writes code\"\nagent = \"omp\"\nmodel = \"opus\"\n";

fn enabled(loaded: &Loaded) -> Vec<String> {
    loaded
        .config
        .subagents()
        .enabled()
        .map(|(name, _)| name.to_owned())
        .collect()
}

#[test]
fn subagents_merge_per_field_across_the_user_and_project_files() {
    let files = MemFiles::default()
        .with(
            GLOBAL,
            &format!(
                "{CODER}[subagents.reviewer]\ndescription = \"Reviews\"\nagent = \"codex\"\nwrite = false\n[projects.\"/code/app\"]\nsubagents.coder.effort = \"high\"\n"
            ),
        )
        .with(
            PROJECT_DIR,
            "[subagents]\nuse = \"only\"\n[subagents.coder]\nmodel = \"sonnet\"\n[subagents.reviewer]\nenabled = false\n",
        );
    let loaded = load(&files, &[]);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    let subagents = loaded.config.subagents();
    assert_eq!(subagents.usage, SubagentUse::Only);
    assert_eq!(
        subagents.defs["coder"],
        SubagentDef {
            description: "Writes code".to_owned(),
            agent: "omp".to_owned(),
            model: Some("sonnet".to_owned()),
            effort: Some("high".to_owned()),
            write: true,
            prompt: None,
            enabled: true,
            roles: None,
            explicit: false,
        }
    );
    assert!(!subagents.defs["reviewer"].write);
    assert_eq!(enabled(&loaded), ["coder"]);
    let shown = render(loaded.config.tree(), true, &[]);
    assert!(
        shown.contains(&format!(
            "[subagents.coder]\nagent = \"omp\"  # {GLOBAL}:3:9\n"
        )) && shown.contains(&format!("model = \"sonnet\"  # {PROJECT_DIR}:4:9\n")),
        "{shown}"
    );
}

fn visible(loaded: &Loaded, role: &str) -> Vec<String> {
    loaded
        .config
        .subagents()
        .visible(role)
        .map(|(name, _)| name.to_owned())
        .collect()
}

#[test]
fn a_subagent_s_roles_are_exact_and_replaced_by_a_higher_layer() {
    let global = format!(
        "{CODER}roles = [\"rexomp_tab\", \"ask\"]\nexplicit = true\n[subagents.reviewer]\ndescription = \"Reviews\"\nagent = \"codex\"\n"
    );
    let loaded = load(&MemFiles::default().with(GLOBAL, &global), &[]);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    assert!(loaded.config.subagents().defs["coder"].explicit);
    for role in SETTINGS_ROLES {
        let expected: &[&str] = if ["rexomp_tab", "ask"].contains(&role) {
            &["coder", "reviewer"]
        } else {
            &["reviewer"]
        };
        assert_eq!(visible(&loaded, role), expected, "{role}");
    }

    let files = MemFiles::default().with(GLOBAL, &global).with(
        PROJECT_DIR,
        "subagents.coder.roles = [\"child_tab\"]\nsubagents.reviewer.enabled = false\n",
    );
    let loaded = load(&files, &[]);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    assert_eq!(visible(&loaded, "child_tab"), ["coder"]);
    assert!(visible(&loaded, "rexomp_tab").is_empty());
    assert!(loaded.config.subagents().defs["coder"].explicit);
    assert_eq!(enabled(&loaded), ["coder"]);
}

#[test]
fn a_policy_by_role_turns_subagents_on_or_off_for_that_role_only() {
    let one_on = format!(
        "[subagents]\nuse = \"off\"\nuse_by_role.rexomp_tab = \"prefer\"\nuse_by_role.child_tab = \"off\"\n{CODER}[subagents.asker]\ndescription = \"Asks\"\nagent = \"omp\"\nroles = [\"ask\", \"child_tab\"]\n"
    );
    let loaded = load(&MemFiles::default().with(GLOBAL, &one_on), &[]);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    for role in SETTINGS_ROLES {
        let expected: &[&str] = if role == "rexomp_tab" {
            &["coder"]
        } else {
            &[]
        };
        assert_eq!(visible(&loaded, role), expected, "{role}");
    }
    // `asker` is only for roles whose policy is `off`.
    assert_eq!(enabled(&loaded), ["coder"]);
    assert_eq!(loaded.config.subagent_view(), SubagentView::Panel);

    let one_off = format!("subagents.use_by_role.master = \"off\"\n{CODER}");
    let loaded = load(&MemFiles::default().with(GLOBAL, &one_off), &[]);
    assert!(visible(&loaded, "master").is_empty());
    assert_eq!(visible(&loaded, "rexomp_tab"), ["coder"]);
    assert_eq!(
        loaded.config.subagents().usage_for("ask"),
        SubagentUse::Prefer
    );
    assert_eq!(enabled(&loaded), ["coder"]);

    let hidden = format!("{one_off}roles = [\"master\"]\n");
    let loaded = load(&MemFiles::default().with(GLOBAL, &hidden), &[]);
    assert!(enabled(&loaded).is_empty());
    assert_eq!(loaded.config.subagent_view(), SubagentView::Panes);
}

#[test]
fn a_wrong_role_or_policy_is_reported_with_its_key_value_and_accepted_ones() {
    const ROLES: &str = "master, rexomp_tab, child_tab, ask, setup, dashboard, trigger";
    const OFF: &str = "; the subagent is off until this is fixed";
    for (line, expected) in [
        (
            "roles = [\"rexomp_tab\", \"kid\"]",
            format!(
                "roles`: expected a list of roles among {ROLES}, found [\"rexomp_tab\", \"kid\"]{OFF}"
            ),
        ),
        (
            "roles = \"rexomp_tab\"",
            format!("roles`: expected a list of roles among {ROLES}, found \"rexomp_tab\"{OFF}"),
        ),
        (
            "roles = [1]",
            format!("roles`: expected a list of roles among {ROLES}, found [1]{OFF}"),
        ),
        (
            "roles = []",
            format!(
                "roles`: expected at least one role (to turn the subagent off, use `enabled = false`), found []{OFF}"
            ),
        ),
        (
            "explicit = \"yes\"",
            format!("explicit`: expected a boolean, found \"yes\"{OFF}"),
        ),
    ] {
        let loaded = load(
            &MemFiles::default().with(GLOBAL, &format!("{CODER}{line}\n")),
            &[],
        );
        let errors = messages(&loaded, Severity::Error);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(
            errors[0].ends_with(&format!("`subagents.coder.{expected}")),
            "{errors:?}"
        );
        assert!(enabled(&loaded).is_empty(), "{line}");
        assert!(!loaded.config.subagents().defs["coder"].write, "{line}");
    }

    for (line, expected) in [
        (
            "use_by_role.kid = \"ask\"",
            format!("`subagents.use_by_role.kid`: unknown role; expected one of {ROLES}; ignored"),
        ),
        (
            "use_by_role.ask = \"never\"",
            "`subagents.use_by_role.ask`: expected one of prefer, only, ask, off, native, found \"never\"; value ignored".to_owned(),
        ),
        (
            "use_by_role = \"native\"",
            "`subagents.use_by_role`: expected a table, found \"native\"; value ignored".to_owned(),
        ),
    ] {
        let text = format!("[subagents]\n{line}\n{CODER}");
        let loaded = load(&MemFiles::default().with(GLOBAL, &text), &[]);
        let errors = messages(&loaded, Severity::Error);
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].ends_with(&expected), "{errors:?}");
        assert_eq!(visible(&loaded, "ask"), ["coder"], "{line}");
    }

    let named = "[subagents.use_by_role]\ndescription = \"x\"\nagent = \"omp\"\n";
    let loaded = load(&MemFiles::default().with(GLOBAL, named), &[]);
    assert_eq!(loaded.errors(), 2, "{:?}", loaded.diagnostics);
    assert_eq!(loaded.config.subagents(), Subagents::default());
}

#[test]
fn the_subagent_view_is_the_panel_only_once_a_subagent_is_enabled() {
    let view = |text: &str| {
        let loaded = load(&MemFiles::default().with(GLOBAL, text), &[]);
        assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
        (enabled(&loaded).len(), loaded.config.subagent_view())
    };
    assert_eq!(view(""), (0, SubagentView::Panes));
    assert_eq!(view(CODER), (1, SubagentView::Panel));
    assert_eq!(
        view(&format!("subagents.use = \"off\"\n{CODER}")),
        (0, SubagentView::Panes)
    );
    assert_eq!(
        view(&format!("{CODER}enabled = false\n")),
        (0, SubagentView::Panes)
    );
    assert_eq!(
        view(&format!("ui.subagent_view = \"panes\"\n{CODER}")),
        (1, SubagentView::Panes)
    );
    assert_eq!(
        view("ui.subagent_view = \"panel\"\n"),
        (0, SubagentView::Panel)
    );
}

#[test]
fn a_wrong_subagent_is_reported_with_its_key_and_fix_and_never_runs() {
    for (text, expected) in [
        (
            "[subagents.coder]\ndescription = \"x\"\nagent = \"gemini\"\n",
            "`subagents.coder.agent`: expected one of omp, claude, codex, agy, found \"gemini\"",
        ),
        (
            "[subagents.coder]\nagent = \"omp\"\n",
            "`subagents.coder`: `description` missing",
        ),
        (
            "[subagents.coder]\ndescription = \"x\"\n",
            "`subagents.coder`: `agent` missing",
        ),
        (
            "[subagents.coder]\nmodel = \"opus\"\n",
            "`subagents.coder`: `description` and `agent` missing",
        ),
        (
            "[subagents.send]\ndescription = \"x\"\nagent = \"omp\"\n",
            "`subagents.send`: this name is reserved",
        ),
        (
            "[subagents.\"My coder\"]\ndescription = \"x\"\nagent = \"omp\"\n",
            "`subagents.My coder`: invalid name; use lowercase letters",
        ),
        (
            "[subagents.coder]\ndescription = \"x\"\nagent = \"omp\"\nwirte = false\n",
            "`subagents.coder.wirte`: unknown field (expected description, agent, model, effort, write, prompt, enabled, roles, explicit)",
        ),
        (
            "[subagents]\nusage = \"only\"\n",
            "`subagents.usage`: expected a subagent's table",
        ),
    ] {
        let loaded = load(&MemFiles::default().with(GLOBAL, text), &[]);
        let errors = messages(&loaded, Severity::Error);
        assert_eq!(errors.len(), 1, "{text}: {errors:?}");
        assert!(
            errors[0].starts_with(GLOBAL) && errors[0].contains(expected),
            "{errors:?}"
        );
        assert!(enabled(&loaded).is_empty(), "{text}");
    }
}

#[test]
fn a_wrong_project_override_does_not_fall_back_to_the_user_s_subagent() {
    let files = MemFiles::default()
        .with(GLOBAL, CODER)
        .with(PROJECT_DIR, "[subagents.coder]\nwrite = \"no\"\n");
    let loaded = load(&files, &[]);
    assert_eq!(loaded.errors(), 1, "{:?}", loaded.diagnostics);
    assert!(enabled(&loaded).is_empty());
    assert!(!loaded.config.subagents().defs["coder"].write);
}

#[test]
fn subagents_of_the_repo_file_and_the_environment_are_ignored_with_a_warning() {
    let files = MemFiles::default().with(
        REPO_DIR,
        &format!(
            "user.name = \"repo\"\nagent.child_tab = \"codex\"\nsubagents.use_by_role.child_tab = \"native\"\n{CODER}"
        ),
    );
    let loaded = load(
        &files,
        &[
            ("REXOMP_SUBAGENTS__USE", "only"),
            ("REXOMP_SUBAGENTS__USE_BY_ROLE__MASTER", "only"),
        ],
    );
    assert_eq!(
        (loaded.errors(), loaded.warnings()),
        (0, 3),
        "{:?}",
        loaded.diagnostics
    );
    assert!(
        messages(&loaded, Severity::Warning)[0].contains("not read from the repo's shared file")
    );
    assert_eq!(loaded.config.subagents(), Subagents::default());
    assert_eq!(loaded.config.user().name, "repo");
    assert_eq!(loaded.config.agent("child_tab").unwrap().name, "codex");
}

#[test]
fn a_broken_file_is_skipped_or_replaced_by_its_last_good_version() {
    let mut last_good = HashMap::new();
    let good = MemFiles::default().with(GLOBAL, "user.name = \"Jonas\"\n");
    build(&sources(&[]), &good, &mut last_good);

    let broken = MemFiles::default()
        .with(GLOBAL, "user.name = \"Jonas\nuser.language = \"French\"\n")
        .with(PROJECT_DIR, "models.ask = \"dir\"\n");
    let first_run = load(&broken, &[]);
    assert_eq!(first_run.layers[2].state, LayerState::Invalid);
    assert_eq!(first_run.config.user().name, "the user");
    assert_eq!(first_run.config.models().ask, "dir");
    assert_eq!(first_run.errors(), 1);
    assert!(
        messages(&first_run, Severity::Error)[0].starts_with(&format!("{GLOBAL}:1:")),
        "{:?}",
        first_run.diagnostics
    );

    let reload = build(&sources(&[]), &broken, &mut last_good);
    assert_eq!(reload.layers[2].state, LayerState::LastGood);
    assert_eq!(reload.config.user().name, "Jonas");
    assert!(messages(&reload, Severity::Error)[0].ends_with("using its last good version"));
}

#[test]
fn unreadable_files_warn_and_are_skipped() {
    let files = MemFiles {
        denied: vec![PathBuf::from(PROJECT_DIR)],
        ..MemFiles::default()
    };
    let loaded = load(&files, &[]);
    assert_eq!(loaded.warnings(), 1);
    assert!(matches!(loaded.layers[3].state, LayerState::Unreadable(_)));
}

#[test]
fn unknown_keys_warn_without_blocking_the_rest() {
    let files = MemFiles::default().with(
        GLOBAL,
        "colour = \"red\"\n[user]\nname = \"Jonas\"\nnick = \"J\"\n",
    );
    let loaded = load(&files, &[("REXOMP_USER__AGE", "3")]);
    assert_eq!(
        messages(&loaded, Severity::Warning),
        [
            format!("{GLOBAL}:1:1: warning: unknown key `colour`, ignored"),
            format!("{GLOBAL}:4:1: warning: unknown key `user.nick`, ignored"),
            "env REXOMP_USER__AGE: warning: unknown key `user.age`, ignored".to_owned(),
        ]
    );
    assert_eq!(loaded.config.user().name, "Jonas");
}

/// A realistic rexomp 0.x file: it shares the global path, so it must load with notes only.
const LEGACY_0X: &str = r#"
[notion]
token = "secret_abc"

[[notion.sources]]
database = "0123456789abcdef"
filter = { property = "Status", status = { does_not_equal = "Done" } }

[[notion.sources.workflow]]
title_contains = "[Bug]"
on_start = { set = { Status = { status = { name = "In progress" } } } }
on_finish = { require = ["pr"], set = { Status = { status = { name = "Review" } } } }

[worktree]
init_pane_percent = 40
[worktree.init]
zed_tasks = "~/.config/zed/tasks.json"
[worktree.tasks]
pinned = ["dev", "test"]

[editor]
command = "code"

[persona]
name = "Kiki"

[assistant]
max_prepared = 3
[assistant.slack]
token = "xoxp-1"
user = "U1"

[ui]
button_style = "left-bar"
icons = false
main_tab_prefix = "◆ "

[screensaver]
idle_minutes = 5

[work]
refresh_seconds = 3

[preview]
width_percent = 35

[run]
command = "npm run dev"
url = "http://localhost:3000"

[github]
repo = "acme/app"

[prompts]
finish = "Wrap up"

[[templates]]
label = "Fix"
task = "Fix the failing test"

[projects."/code/app"]
notion = {}
editor = { command = "nvim" }
"#;

#[test]
fn a_rexomp_0x_file_loads_with_notes_only_and_keeps_shared_settings() {
    let files = MemFiles::default().with(GLOBAL, LEGACY_0X);
    let loaded = load(
        &files,
        &[("REXOMP_NOTION_TOKEN", "t"), ("REXOMP_ROLE", "rexomp_tab")],
    );
    assert_eq!(loaded.errors(), 0, "{:?}", loaded.diagnostics);
    assert_eq!(loaded.warnings(), 0, "{:?}", loaded.diagnostics);
    assert_eq!(
        messages(&loaded, Severity::Note).len(),
        13,
        "{:?}",
        loaded.diagnostics
    );
    let config = &loaded.config;
    assert_eq!(config.editor(), "nvim");
    assert_eq!(config.persona(), "Kiki");
    assert_eq!(
        get(config.tree(), &["ui", "button_style"]).map(|node| &node.value),
        Some(&Value::String("left-bar".into()))
    );
    let shown = render(config.tree(), false, &[]);
    assert!(
        !shown.contains("secret_abc") && !shown.contains("xoxp"),
        "{shown}"
    );
}

#[test]
fn projects_tables_outside_the_global_file_are_ignored() {
    let files =
        MemFiles::default().with(PROJECT_DIR, "[projects.\"/code/app\"]\nuser.name = \"x\"\n");
    let loaded = load(&files, &[]);
    assert_eq!(loaded.warnings(), 1, "{:?}", loaded.diagnostics);
    assert_eq!(loaded.config.user().name, "the user");
}

#[test]
fn env_values_follow_the_schema_types() {
    let loaded = load(
        &MemFiles::default(),
        &[
            ("REXOMP_USER__NAME", "42"),
            ("REXOMP_UI__SCREENSAVER__IDLE_MINUTES", "5"),
            ("REXOMP_TIMEOUTS__GH_MS", "soon"),
            ("REXOMP_PLUGINS__ENABLED", "[\"usage\"]"),
            ("REXOMP_LOG", "debug"),
        ],
    );
    assert_eq!(loaded.config.user().name, "42");
    assert_eq!(
        get(loaded.config.tree(), &["ui", "screensaver", "idle_minutes"]).map(|node| &node.value),
        Some(&Value::Integer(5))
    );
    assert_eq!(loaded.config.timeouts().gh, Duration::from_secs(5));
    assert_eq!(loaded.errors(), 1, "{:?}", loaded.diagnostics);
    assert_eq!(
        origin(&loaded, &["plugins", "enabled"]),
        "env REXOMP_PLUGINS__ENABLED"
    );
}

#[test]
fn a_new_pane_gets_the_accepted_overrides_unchanged() {
    let passed = |env: &[(&str, &str)]| -> Vec<(String, String)> { sources(env).passed_on() };
    let owned = |env: &[(&str, &str)]| -> Vec<(String, String)> {
        env.iter()
            .map(|(var, raw)| ((*var).to_owned(), (*raw).to_owned()))
            .collect()
    };
    let accepted = [
        ("REXOMP_AGENTS__CODEX__EFFORT", "{ master = \"high\" }"),
        ("REXOMP_AGENT__CHILD_TAB", "claude"),
        ("REXOMP_EDITOR__NAME", ""),
        ("REXOMP_SPAWN__WORKTREE", "false"),
        ("REXOMP_TIMEOUTS__GH_MS", "9_000"),
        ("REXOMP_USER__NAME", "a \"b\" 'c' = $d\nREXOMP_X__Y=e"),
        ("REXOMP_spawn__branch_template", "x/{slug}"),
    ];
    assert_eq!(passed(&accepted), owned(&accepted));
    for refused in [
        // Not settings, or not accepted.
        ("REXOMP_STATE", "/s"),
        ("REXOMP_USER__AGE", "3"),
        ("REXOMP_SPAWN__WORKTREE", "no"),
        ("REXOMP_TIMEOUTS__GH_MS", "0"),
        ("REXOMP_AGENT__KIND", "command"),
        ("REXOMP_AGENTS__CODEX", "{ nope = 1 }"),
        // Read from the files only.
        ("REXOMP_AGENTS__CODEX__SANDBOX", "danger-full-access"),
        ("REXOMP_agents__Codex__sandbox", "danger-full-access"),
        (
            "REXOMP_AGENTS__CODEX",
            "{ sandbox = \"danger-full-access\" }",
        ),
        ("REXOMP_EDITOR__COMMAND", "vim"),
        ("REXOMP_WORKTREE__TASKS__ZED_TASKS", "/tasks.json"),
        (
            "REXOMP_WORKTREE__TASKS__LIST",
            "[{ label = \"l\", command = \"c\" }]",
        ),
        ("REXOMP_WORKTREE__TASKS", "{ pinned = [\"l\"] }"),
        ("REXOMP_PLUGINS__ENABLED", "[\"usage\"]"),
        ("REXOMP_SUBAGENTS__USE", "off"),
    ] {
        assert!(passed(&[refused]).is_empty(), "{refused:?}");
    }
}

#[test]
fn a_key_that_looks_secret_stays_out_of_a_new_pane() {
    let holds = |key: &str| {
        let node = Node {
            value: Value::Boolean(true),
            origin: Origin {
                layer: Layer::Defaults,
                at: None,
            },
        };
        let tree = Tree::from([(key.to_owned(), node)]);
        crate::load::withheld(&tree, &mut Vec::new())
    };
    assert!(holds("api_key"));
    assert!(holds("Token"));
    assert!(!holds("name"));
}

#[test]
fn without_a_project_only_the_global_file_and_env_apply() {
    let files =
        MemFiles::default().with(GLOBAL, "[projects.\"/code/app\"]\nuser.name = \"table\"\n");
    let loaded = build(
        &Sources {
            project: None,
            ..sources(&[])
        },
        &files,
        &mut HashMap::new(),
    );
    assert_eq!(loaded.layers.len(), 2);
    assert_eq!(loaded.config.user().name, "the user");
}

fn placement(global: &str, zed_project: Option<&str>, zed_global: Option<&str>) -> Placement {
    let mut files = MemFiles::default().with(GLOBAL, global);
    if let Some(dir) = zed_project {
        files = files.with(
            "/code/app/.zed/settings.json",
            &format!("// project\n{{ \"git\": {{ \"worktree_directory\": \"{dir}\", }} }}"),
        );
    }
    if let Some(dir) = zed_global {
        files = files.with(
            "/home/u/.config/zed/settings.json",
            &format!("{{ \"git\": {{ \"worktree_directory\": \"{dir}\" }} }}"),
        );
    }
    let loaded = load(&files, &[]);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
    loaded
        .config
        .placement(Path::new("/code/app"), Some(Path::new("/home/u")))
}

#[test]
fn auto_placement_follows_only_the_project_zed_settings() {
    let root = Path::new("/code/app");
    let sibling = placement("", None, Some("../elsewhere"));
    assert_eq!(
        sibling.path(root, "app", "fix-login", "fix/login"),
        PathBuf::from("/code/app-fix-login")
    );
    let zed = placement("", Some("../worktrees"), None);
    assert_eq!(
        zed.path(root, "app", "fix-login", "fix/login"),
        PathBuf::from("/code/worktrees/app/fix/login/app")
    );
    let inside = placement("", Some(".worktrees/"), None);
    assert_eq!(
        inside.path(root, "app", "fix-login", "fix/login"),
        PathBuf::from("/code/app/.worktrees/fix/login/app")
    );
}

#[test]
fn explicit_location_and_dir_override_zed_detection() {
    assert_eq!(
        placement(
            "worktree.location = \"sibling\"\n",
            Some("../worktrees"),
            None
        ),
        Placement::Sibling {
            parent: PathBuf::from("/code")
        }
    );
    assert_eq!(
        placement("worktree.location = \"zed\"\n", None, Some("~/wt")),
        Placement::Zed {
            directory: PathBuf::from("/home/u/wt")
        }
    );
    assert_eq!(
        placement("worktree.location = \"zed\"\n", None, None),
        Placement::Zed {
            directory: PathBuf::from("/code/worktrees")
        }
    );
    assert_eq!(
        placement(
            "[worktree]\nlocation = \"sibling\"\ndir = \"~/trees\"\n",
            None,
            None
        ),
        Placement::Sibling {
            parent: PathBuf::from("/home/u/trees")
        }
    );
}

#[test]
fn render_appends_a_note_to_the_matching_line_only() {
    let shown = render(
        load(&MemFiles::default(), &[]).config.tree(),
        true,
        &[("ui.subagent_layout", "check Rex")],
    );
    assert!(
        shown.contains("subagent_layout = \"auto\"  # default  # check Rex\n"),
        "{shown}"
    );
    assert_eq!(shown.matches("check Rex").count(), 1, "{shown}");
}

#[test]
fn render_shows_origins_and_redacts_secrets() {
    let files = MemFiles::default().with(
        GLOBAL,
        "[user]\nname = \"Jonas\"\n[plugins.deploy]\napi_token = \"t0p\"\nregions = [\"eu\", \"us\"]\n",
    );
    let shown = render(load(&files, &[]).config.tree(), true, &[]);
    assert!(
        shown.contains(&format!("name = \"Jonas\"  # {GLOBAL}:2:8\n")),
        "{shown}"
    );
    assert!(
        shown.contains("language = \"English\"  # default\n"),
        "{shown}"
    );
    assert!(
        shown.contains("[plugins.deploy]\napi_token = \"<redacted>\""),
        "{shown}"
    );
    assert!(shown.contains("regions = [\"eu\", \"us\"]"), "{shown}");
    assert!(!shown.contains("t0p"));
}

#[test]
fn render_defaults_stamps_the_version_describes_each_key_and_loads_cleanly() {
    let shown = render_defaults();
    assert!(
        shown.starts_with(&format!("v = \"{}\"\n", version::current())),
        "{shown}"
    );
    assert!(
        shown.contains(
            "[user]\n# Your name as the agents address you; defaults to \"the user\".\nname = \"the user\"\n"
        ),
        "{shown}"
    );
    assert!(shown.contains("[ui.screensaver]\n"), "{shown}");
    assert!(shown.contains("\n# color_theme =\n"), "{shown}");
    let loaded = load(&MemFiles::default().with(GLOBAL, &shown), &[]);
    assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
}
