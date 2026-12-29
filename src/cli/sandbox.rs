//! What a subagent may change: never more than its caller. omp, Claude Code and agy are held by
//! macOS's `sandbox-exec`, Codex by its own sandbox (`codex/flags.rs`): one inside another fails.

use std::ffi::OsString;
use std::fmt::{self, Display};
use std::fs;
use std::path::{Path, PathBuf};

use rexomp_agent::AgentKind;
use rexomp_domain::state::{RexompTabStatus, State};
use rexomp_store::paths::{Project, StateDir};

/// Set for a limited subagent; its rexomp commands and its guard read it.
pub const RIGHTS_ENV: &str = "REXOMP_SUB_RIGHTS";
pub const LIMITED: &str = "limited";

/// What a limited subagent and its hooks need of `rexomp`. The others start an agent or a command
/// outside the sandbox, or change what one will do.
const COMMANDS: [&str; 10] = [
    "memory",
    "view",
    "_agy",
    "_agy-hook",
    "_codex",
    "_codex-hook",
    "_ext",
    "_guard",
    "_inbox",
    "_link",
];

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SubRights {
    /// As its caller, which has no limit of its own.
    Caller,
    /// `folder` and, to commit, `git`; without `git` it never commits.
    Folder {
        folder: PathBuf,
        git: Vec<PathBuf>,
        /// The caller is itself in a sandbox, so its subagent cannot do without one.
        caller_sandboxed: bool,
    },
    ReadOnly,
}

impl SubRights {
    /// From the records alone: an agent can change its environment. `codex_full` is
    /// `agents.codex.sandbox = "danger-full-access"`.
    pub fn of(state: &State, caller_block: &str, write: bool, codex_full: bool) -> SubRights {
        let tab = state.rexomp_tabs.iter().find(|tab| {
            tab.block.as_deref() == Some(caller_block) && tab.status != RexompTabStatus::Wrapped
        });
        let Some(tab) = tab.filter(|_| write) else {
            return SubRights::ReadOnly;
        };
        let folder = PathBuf::from(&tab.worktree);
        let caller_sandboxed =
            !codex_full && AgentKind::recorded(tab.agent.as_deref()) == Ok(AgentKind::Codex);
        if tab.in_place {
            return SubRights::Folder {
                folder,
                git: Vec::new(),
                caller_sandboxed,
            };
        }
        if !caller_sandboxed {
            return SubRights::Caller;
        }
        SubRights::Folder {
            git: Self::worktree_git(&folder).unwrap_or_default(),
            folder,
            caller_sandboxed,
        }
    }

    pub fn is_limited(&self) -> bool {
        *self != SubRights::Caller
    }

    pub fn is_read_only(&self) -> bool {
        *self == SubRights::ReadOnly
    }

    pub fn may_commit(&self) -> bool {
        match self {
            SubRights::Caller => true,
            SubRights::Folder { git, .. } => !git.is_empty(),
            SubRights::ReadOnly => false,
        }
    }

    /// What git writes to commit, push, fetch, stash and rebase in a linked worktree; `None` in a
    /// main checkout. Never the repository's `hooks` nor `config`: git runs programs they name.
    pub fn worktree_git(cwd: &Path) -> Option<Vec<PathBuf>> {
        let own = Project::git_dir(cwd)?;
        let common = fs::read_to_string(own.join("commondir")).ok()?;
        let common = real(&own.join(common.trim()));
        Some(
            std::iter::once(real(&own))
                .chain(
                    ["objects", "refs", "logs", "packed-refs", "packed-refs.lock"]
                        .map(|name| common.join(name)),
                )
                .collect(),
        )
    }
}

/// The path without links, also when its end does not exist yet: a sandbox compares real paths.
pub fn real(path: &Path) -> PathBuf {
    path.ancestors()
        .find_map(|head| {
            let tail = path.strip_prefix(head).ok()?;
            let head = head.canonicalize().ok()?;
            Some(if tail.as_os_str().is_empty() {
                head
            } else {
                head.join(tail)
            })
        })
        .unwrap_or_else(|| path.to_owned())
}

#[derive(PartialEq, Eq, Debug)]
pub struct Refused(String);

impl Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where a subagent runs.
pub struct Sandbox<'a> {
    pub sub: &'a str,
    pub cwd: &'a Path,
    pub root: &'a Path,
    pub state: &'a StateDir,
    pub home: &'a Path,
}

impl Sandbox<'_> {
    /// `argv` inside the limits of `rights`.
    pub fn wrap(
        &self,
        rights: &SubRights,
        agent: AgentKind,
        argv: Vec<String>,
    ) -> Result<Vec<String>, Refused> {
        self.wrap_on(cfg!(target_os = "macos"), rights, agent, argv)
    }

    fn wrap_on(
        &self,
        macos: bool,
        rights: &SubRights,
        agent: AgentKind,
        argv: Vec<String>,
    ) -> Result<Vec<String>, Refused> {
        if !rights.is_limited() || agent == AgentKind::Codex {
            return Ok(argv);
        }
        if macos {
            let inbox = self.inbox();
            fs::create_dir_all(&inbox)
                .map_err(|error| Refused(format!("{}: {error}", inbox.display())))?;
            let profile = self.profile(rights, agent, |name| std::env::var_os(name));
            return Ok(
                ["/usr/bin/sandbox-exec".to_owned(), "-p".to_owned(), profile]
                    .into_iter()
                    .chain(argv)
                    .collect(),
            );
        }
        match rights {
            // "Never commits" is then only in its prompt, as it is for its caller.
            SubRights::Folder {
                caller_sandboxed: false,
                ..
            } => Ok(argv),
            _ => {
                let what = if rights.is_read_only() {
                    "a read-only subagent"
                } else {
                    "a subagent of a sandboxed Codex agent"
                };
                Err(Refused(format!(
                    "{what} cannot run on {} on this system: nothing there can stop its commands from writing. Use agent = \"codex\" for it.",
                    agent.name()
                )))
            }
        }
    }

    /// The last rule that matches wins.
    fn profile(
        &self,
        rights: &SubRights,
        agent: AgentKind,
        env: impl Fn(&str) -> Option<OsString>,
    ) -> String {
        let dir = |name: &str| {
            env(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let harness = Harness::new(agent, self.home, &dir);
        let temp = [PathBuf::from("/dev"), PathBuf::from("/tmp")]
            .into_iter()
            .chain(dir("TMPDIR"));
        let mut rules = vec![
            "(version 1)(allow default)(deny file-write*)".to_owned(),
            rule("allow file-write*", "subpath", temp),
            // A checkout may itself be under the temp folder.
            rule(
                "deny file-write*",
                "subpath",
                [self.root, self.cwd, self.state.path()].map(Path::to_owned),
            ),
            rule("allow file-write*", "subpath", harness.dirs),
            rule("allow file-write*", "prefix", harness.prefixes),
            // Tokens: macOS writes them from the harness's own process.
            rule(
                "allow file-write*",
                "prefix",
                [self.home.join("Library/Keychains/login.keychain-db")],
            ),
            // MCP servers started with `npx`.
            rule("allow file-write*", "subpath", [self.home.join(".npm")]),
            rule("deny file-write*", "subpath", harness.settings),
            rule("allow file-write*", "subpath", self.state_parts(agent)),
        ];
        if let SubRights::Folder { folder, git, .. } = rights {
            rules.push(rule(
                "allow file-write*",
                "subpath",
                std::iter::once(folder.clone()),
            ));
            rules.push(rule(
                "deny file-write*",
                "subpath",
                std::iter::once(folder.join(".git")),
            ));
            if !git.is_empty() {
                rules.push(rule("allow file-write*", "subpath", git.iter().cloned()));
            }
        }
        // Rex and omp's daemon start commands for whoever asks, outside this sandbox.
        rules.push(rule(
            "deny network-outbound",
            "subpath",
            [
                self.home.join("Library/Application Support/rex"),
                self.home.join(".omp/run"),
            ],
        ));
        rules.concat()
    }

    fn inbox(&self) -> PathBuf {
        self.state.path().join("inbox/subs").join(self.sub)
    }

    /// Not `intents`, which change any agent's record, nor `terms`, whose commands Rex runs.
    fn state_parts(&self, agent: AgentKind) -> Vec<PathBuf> {
        let state = self.state.path();
        let hooks = (agent == AgentKind::Agy).then(|| state.join("agy-hooks"));
        [self.inbox(), self.state.tmp(), self.state.logs()]
            .into_iter()
            .chain(hooks)
            .collect()
    }
}

/// What a harness writes for itself, and the user's own settings inside it.
struct Harness {
    dirs: Vec<PathBuf>,
    prefixes: Vec<PathBuf>,
    settings: Vec<PathBuf>,
}

impl Harness {
    fn new(agent: AgentKind, home: &Path, dir: &impl Fn(&str) -> Option<PathBuf>) -> Harness {
        let within = |base: &Path, names: &[&str]| -> Vec<PathBuf> {
            names.iter().map(|name| base.join(name)).collect()
        };
        match agent {
            AgentKind::Omp => {
                let own = home.join(".omp");
                let data = dir("PI_CODING_AGENT_DIR").unwrap_or_else(|| own.join("agent"));
                Harness {
                    settings: within(
                        &data,
                        &[
                            ".env",
                            "AGENTS.md",
                            "RULES.md",
                            "agents",
                            "commands",
                            "config.yml",
                            "extensions",
                            "mcp.json",
                            "models.yml",
                            "rules",
                            "skills",
                        ],
                    ),
                    dirs: vec![own, data],
                    prefixes: Vec::new(),
                }
            }
            AgentKind::Claude => {
                let own = dir("CLAUDE_CONFIG_DIR").unwrap_or_else(|| home.join(".claude"));
                Harness {
                    settings: within(
                        &own,
                        &[
                            "CLAUDE.md",
                            "agents",
                            "commands",
                            "hooks",
                            "rules",
                            "settings.json",
                            "settings.local.json",
                            "skills",
                        ],
                    ),
                    dirs: vec![
                        own,
                        home.join("Library/Caches/claude-cli-nodejs"),
                        home.join(".cache/claude"),
                        home.join(".local/state/claude"),
                    ],
                    prefixes: vec![home.join(".claude.json")],
                }
            }
            AgentKind::Agy => {
                let own = home.join(".gemini");
                Harness {
                    settings: within(
                        &own,
                        &[
                            "GEMINI.md",
                            "antigravity-cli/settings.json",
                            "config/AGENTS.md",
                            "config/mcp_config.json",
                            "config/rules",
                            "config/skills",
                            "settings.json",
                        ],
                    ),
                    dirs: vec![
                        own,
                        home.join(".cache/antigravity"),
                        home.join("Library/Application Support/antigravity"),
                    ],
                    prefixes: Vec::new(),
                }
            }
            AgentKind::Codex => Harness {
                dirs: Vec::new(),
                prefixes: Vec::new(),
                settings: Vec::new(),
            },
        }
    }
}

fn rule(action: &str, filter: &str, paths: impl IntoIterator<Item = PathBuf>) -> String {
    let filters: String = paths
        .into_iter()
        .map(|path| format!("({filter} {})", quoted(&real(&path))))
        .collect();
    if filters.is_empty() {
        // Without a filter, the rule would hold for every path.
        return String::new();
    }
    format!("({action} {filters})")
}

fn quoted(path: &Path) -> String {
    let text = path.to_string_lossy();
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Why this `rexomp` command is refused here; `None` for every agent but a limited subagent.
pub fn command_refusal() -> Option<String> {
    is_limited_here()
        .then(|| refused(std::env::args().skip(1)))
        .flatten()
}

pub fn is_limited_here() -> bool {
    std::env::var_os(RIGHTS_ENV).is_some_and(|value| value == LIMITED)
}

fn refused(mut args: impl Iterator<Item = String>) -> Option<String> {
    let command = args.next().unwrap_or_default();
    let allowed = COMMANDS.contains(&command.as_str())
        || (command == "plugin" && args.next().as_deref() == Some("omp-commands"));
    (!allowed).then(|| {
        format!(
            "rexomp {command} is refused in a subagent with limited rights: it would act outside them. Run commands directly in your shell, and put what is left to do in your answer."
        )
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use rexomp_agent::AgentKind;
    use rexomp_domain::state::State;
    use rexomp_store::paths::StateDir;
    use serde_json::json;

    use super::{Sandbox, SubRights, refused};

    struct Repo {
        _tmp: tempfile::TempDir,
        base: PathBuf,
        root: PathBuf,
        worktree: PathBuf,
        home: PathBuf,
        state: StateDir,
    }

    impl Repo {
        fn new() -> Repo {
            let tmp = tempfile::tempdir().unwrap();
            let base = tmp.path().canonicalize().unwrap().join(r#"a (b) "q" é\x"#);
            let repo = Repo {
                root: base.join("repo"),
                worktree: base.join("wt"),
                home: base.join("home"),
                state: StateDir::new(base.join("state")),
                base,
                _tmp: tmp,
            };
            for dir in [&repo.root, &repo.home, &repo.base.join("tmp")] {
                fs::create_dir_all(dir).unwrap();
            }
            repo.state.create().unwrap();
            repo
        }

        fn link_worktree(&self) {
            let own = self.root.join(".git/worktrees/wt");
            fs::create_dir_all(&own).unwrap();
            fs::create_dir_all(&self.worktree).unwrap();
            fs::write(own.join("commondir"), "../..\n").unwrap();
            fs::write(
                self.worktree.join(".git"),
                format!("gitdir: {}\n", own.display()),
            )
            .unwrap();
        }

        fn sandbox<'a>(&'a self, cwd: &'a Path) -> Sandbox<'a> {
            Sandbox {
                sub: "s1",
                cwd,
                root: &self.root,
                state: &self.state,
                home: &self.home,
            }
        }

        fn tab(&self, agent: &str, in_place: bool) -> State {
            let worktree = if in_place { &self.root } else { &self.worktree };
            let mut state = State::default();
            state.rexomp_tabs.push(
                serde_json::from_value(json!({
                    "slug": "t", "type": "feat", "title": "t", "branch": "t", "base": "main",
                    "worktree": worktree, "location_policy": "none", "block": "b1",
                    "status": "active", "agent": agent, "created_at": 1, "in_place": in_place,
                }))
                .unwrap(),
            );
            state
        }
    }

    #[test]
    fn a_sub_never_has_more_rights_than_its_recorded_caller() {
        let repo = Repo::new();
        repo.link_worktree();
        let of = |agent: &str, in_place, block: &str, write, full| {
            SubRights::of(&repo.tab(agent, in_place), block, write, full)
        };
        for agent in ["omp", "claude", "agy"] {
            assert_eq!(of(agent, false, "b1", true, false), SubRights::Caller);
        }
        assert_eq!(of("codex", false, "b1", true, true), SubRights::Caller);
        let codex = of("codex", false, "b1", true, false);
        assert!(codex.is_limited() && codex.may_commit());
        assert_eq!(
            of("omp", true, "b1", true, true),
            SubRights::Folder {
                folder: repo.root.clone(),
                git: Vec::new(),
                caller_sandboxed: false,
            }
        );
        assert_eq!(of("omp", false, "b1", false, true), SubRights::ReadOnly);
        assert_eq!(of("omp", false, "other", true, true), SubRights::ReadOnly);
    }

    #[test]
    fn without_a_system_sandbox_what_it_would_enforce_is_refused() {
        let repo = Repo::new();
        repo.link_worktree();
        let sandbox = repo.sandbox(&repo.root);
        let argv = vec!["x".to_owned()];
        let on = |rights: &SubRights, agent| sandbox.wrap_on(false, rights, agent, argv.clone());
        let in_place = |agent: &str| SubRights::of(&repo.tab(agent, true), "b1", true, false);
        assert!(on(&SubRights::ReadOnly, AgentKind::Claude).is_err());
        assert!(on(&in_place("codex"), AgentKind::Omp).is_err());
        for (rights, agent) in [
            (SubRights::Caller, AgentKind::Omp),
            (SubRights::ReadOnly, AgentKind::Codex),
            (in_place("omp"), AgentKind::Omp),
        ] {
            assert_eq!(on(&rights, agent), Ok(argv.clone()));
        }
    }

    #[test]
    fn a_limited_sub_runs_only_what_its_hooks_need() {
        let refused = |line: &str| refused(line.split_whitespace().map(str::to_owned)).is_some();
        for line in ["_inbox claim", "memory get x", "plugin omp-commands"] {
            assert!(!refused(line), "{line}");
        }
        for line in [
            "",
            "term -- ls",
            "pane open",
            "spawn",
            "plugin run",
            "--model x",
            "mine",
        ] {
            assert!(refused(line), "{line}");
        }
    }

    /// The real `sandbox-exec`, on paths with quotes, spaces, parentheses and a backslash.
    #[cfg(target_os = "macos")]
    mod macos {
        use std::ffi::OsString;
        use std::fs;
        use std::path::Path;
        use std::process::Command;

        use rexomp_agent::AgentKind;

        use super::{Repo, SubRights};

        fn git_repo() -> Repo {
            let repo = Repo::new();
            let script = "git init -q -b main && echo one > file && git add . && git commit -qm one && git worktree add -q ../wt -b wt && echo two > file && echo two > ../wt/file";
            assert!(sh(&repo, None, &repo.root, script));
            repo
        }

        fn sh(repo: &Repo, rights: Option<&SubRights>, cwd: &Path, script: &str) -> bool {
            let mut command = Command::new("/usr/bin/sandbox-exec");
            let temp = OsString::from(repo.base.join("tmp"));
            let profile = rights.map_or_else(
                || "(version 1)(allow default)".to_owned(),
                |rights| {
                    repo.sandbox(cwd)
                        .profile(rights, AgentKind::Claude, |name| {
                            (name == "TMPDIR").then(|| temp.clone())
                        })
                },
            );
            command
                .args(["-p", &profile, "/bin/sh", "-c", script])
                .current_dir(cwd)
                .env("HOME", &repo.home)
                .env("STATE", repo.state.path())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .envs(
                    [
                        "GIT_AUTHOR_NAME",
                        "GIT_COMMITTER_NAME",
                        "GIT_AUTHOR_EMAIL",
                        "GIT_COMMITTER_EMAIL",
                    ]
                    .map(|name| (name, "a@example.com")),
                )
                .output()
                .unwrap()
                .status
                .success()
        }

        #[test]
        fn a_read_only_sub_reads_git_and_writes_only_its_own_files() {
            let repo = git_repo();
            fs::create_dir_all(repo.home.join(".claude/projects")).unwrap();
            fs::create_dir_all(repo.state.path().join("inbox/subs")).unwrap();
            let run = |script: &str| sh(&repo, Some(&SubRights::ReadOnly), &repo.worktree, script);
            for script in [
                "git status --short | grep -q file && git diff | grep -q two",
                "echo x > ../tmp/x && echo x > /dev/null",
                "echo x > ~/.claude/projects/x && echo x > ~/.claude.json.tmp",
                "mkdir -p \"$STATE/inbox/subs/s1/new\"",
            ] {
                assert!(run(script), "{script}");
            }
            for script in [
                "echo x > new",
                "echo x > ../repo/file",
                "git commit -qam two",
                "echo x > ~/x",
                "echo x > ~/.claude/settings.json",
                "echo x > \"$STATE/intents/x\"",
                "mkdir -p \"$STATE/terms/x\"",
                "mkdir -p \"$STATE/inbox/subs/s2\"",
            ] {
                assert!(!run(script), "{script}");
            }
        }

        #[test]
        fn a_write_sub_commits_in_its_worktree_only() {
            let repo = git_repo();
            let tab = SubRights::of(&repo.tab("codex", false), "b1", true, false);
            let run = |script: &str| sh(&repo, Some(&tab), &repo.worktree, script);
            assert!(run("echo x > new && git add . && git commit -qm two"));
            for script in [
                "echo x > ../repo/file",
                "echo x > ../repo/.git/hooks/pre-commit",
                "git config a.b c",
                "echo x > .git",
            ] {
                assert!(!run(script), "{script}");
            }
            let in_place = SubRights::of(&repo.tab("omp", true), "b1", true, false);
            let run = |script: &str| sh(&repo, Some(&in_place), &repo.root, script);
            assert!(run("echo x > new"));
            assert!(!run("git add ."));
        }
    }
}
