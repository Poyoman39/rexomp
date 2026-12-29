//! Codex's command-line settings: everything rexomp needs goes through `-c`, never through the
//! user's config.

use std::path::{Path, PathBuf};

use rexomp_store::paths::StateDir;

use crate::cli::sandbox::{SubRights, real};

const PROFILE: &str = "rexomp";
/// The event, its deadline in seconds and what is special about its hook.
const HOOKS: [(&str, u32, &str); 8] = [
    ("SessionStart", 10, ",additionalContextLimit=0"),
    ("UserPromptSubmit", 10, ",additionalContextLimit=0"),
    ("PreToolUse", 5, ",onFailure=\"block\""),
    ("PostToolUse", 5, ""),
    ("SubagentStart", 5, ""),
    ("SubagentStop", 5, ""),
    ("Stop", 10, ""),
    ("Interrupt", 5, ""),
];
pub(super) const HOOK_COUNT: usize = HOOKS.len();

/// A TOML basic string. Not JSON: Codex takes a value its TOML parser refuses (an escaped
/// surrogate pair, a raw DEL) as literal text, without an error.
fn quoted(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for c in text.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            c if c.is_ascii_control() => quoted.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

fn quoted_path(path: &Path) -> String {
    quoted(&path.to_string_lossy())
}

/// A hook's id in Codex and the hash of the definition it trusts.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Trusted {
    pub(super) key: String,
    pub(super) hash: String,
}

/// The shell command of every hook.
pub(super) fn hook_command(bin: &Path) -> String {
    format!(
        "'{}' _codex-hook",
        bin.to_string_lossy().replace('\'', "'\\''")
    )
}

/// What the app-server and the TUI both need: rexomp's hooks, and trust in `cwd`. Without that
/// trust, `thread/start` writes one in the user's config.
pub(super) fn base(cwd: &Path, bin: &Path, trusted: &[Trusted]) -> Vec<String> {
    let command = quoted(&hook_command(bin));
    let events = HOOKS.map(|(event, timeout, extra)| {
        format!(
            "{event}=[{{hooks=[{{type=\"command\",command={command},timeout={timeout}{extra}}}]}}]"
        )
    });
    let state = trusted
        .iter()
        .map(|Trusted { key, hash }| format!("{}={{trusted_hash={}}}", quoted(key), quoted(hash)))
        .collect::<Vec<_>>()
        .join(",");
    configs([
        "features.hooks=true".to_owned(),
        format!("hooks={{{},state={{{state}}}}}", events.join(",")),
        format!(
            "projects={{{}={{trust_level=\"trusted\"}}}}",
            quoted_path(cwd)
        ),
    ])
}

fn configs(values: impl IntoIterator<Item = String>) -> Vec<String> {
    values
        .into_iter()
        .flat_map(|value| ["-c".to_owned(), value])
        .collect()
}

/// What the agent's commands may write, besides `/tmp` and `$TMPDIR`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Access {
    /// The working directory and these paths.
    Workspace(Vec<PathBuf>),
    /// These paths only: the main checkout stays read-only.
    ReadOnly(Vec<PathBuf>),
    /// A limited subagent: `write` only, and `read` stays read-only even under the temp folder.
    /// Its hooks and its inbox run outside the sandbox, so it needs nothing of the state dir.
    Sub {
        read: PathBuf,
        write: Vec<PathBuf>,
    },
    Full,
}

impl Access {
    /// `config` is rexomp's config dir, which `rexomp config set` writes.
    pub(super) fn new(role: &str, cwd: &Path, dir: &StateDir, config: &Path, full: bool) -> Access {
        if full {
            return Access::Full;
        }
        let state = real(dir.path());
        let git = SubRights::worktree_git(cwd);
        match (role, git) {
            ("rexomp_tab", git) => Access::Workspace(
                std::iter::once(state)
                    .chain(git.into_iter().flatten())
                    .collect(),
            ),
            ("trigger", Some(git)) => {
                Access::Workspace([state, real(config)].into_iter().chain(git).collect())
            }
            _ => Access::ReadOnly(vec![state, real(config)]),
        }
    }

    /// A subagent with its caller's rights is what a rexompTab is; a limited one is held even with
    /// `danger-full-access`.
    pub(super) fn of_sub(
        rights: &SubRights,
        cwd: &Path,
        dir: &StateDir,
        config: &Path,
        full: bool,
    ) -> Access {
        let write = match rights {
            SubRights::Caller => return Access::new("rexomp_tab", cwd, dir, config, full),
            SubRights::Folder { folder, git, .. } => {
                std::iter::once(real(folder)).chain(git.clone()).collect()
            }
            SubRights::ReadOnly => Vec::new(),
        };
        Access::Sub {
            read: real(cwd),
            write,
        }
    }

    fn flags(&self) -> Vec<String> {
        match self {
            Access::Full => ["-s", "danger-full-access"].map(str::to_owned).to_vec(),
            Access::Workspace(roots) => {
                let roots: Vec<String> = roots.iter().map(|root| quoted_path(root)).collect();
                let mut flags = ["-s", "workspace-write"].map(str::to_owned).to_vec();
                flags.extend(configs([format!(
                    "sandbox_workspace_write={{network_access=true,writable_roots=[{}]}}",
                    roots.join(",")
                )]));
                flags
            }
            Access::ReadOnly(roots) => Self::profile(roots.iter().map(|root| (root, "write"))),
            Access::Sub { read, write } => Self::profile(
                // A key given twice is an error.
                std::iter::once((read, "read"))
                    .filter(|(read, _)| !write.contains(read))
                    .chain(write.iter().map(|root| (root, "write"))),
            ),
        }
    }

    fn profile<'a>(paths: impl Iterator<Item = (&'a PathBuf, &'a str)>) -> Vec<String> {
        let paths: String = paths
            .map(|(path, access)| format!(",{}=\"{access}\"", quoted_path(path)))
            .collect();
        configs([
            format!(
                "permissions={{{PROFILE}={{extends=\":read-only\",filesystem={{\":tmpdir\"=\"write\",\":slash_tmp\"=\"write\"{paths}}},network={{enabled=true,dangerously_allow_all_unix_sockets=true}}}}}}"
            ),
            format!("default_permissions={}", quoted(PROFILE)),
        ])
    }
}

pub(super) struct Tui<'a> {
    pub(super) base: Vec<String>,
    pub(super) access: &'a Access,
    pub(super) prompt: &'a str,
    pub(super) model: Option<&'a str>,
    pub(super) effort: Option<&'a str>,
    pub(super) thread: &'a str,
    pub(super) message: Option<&'a str>,
}

impl Tui<'_> {
    /// `--no-daemon`: in Codex's shared server, the commands of one pane see another's environment.
    pub(super) fn argv(self) -> Vec<String> {
        let model = self
            .model
            .into_iter()
            .flat_map(|model| ["-m".to_owned(), model.to_owned()]);
        let settings = [
            format!("developer_instructions={}", quoted(self.prompt)),
            "tools.update_plan.enabled=true".to_owned(),
            // Else the Enter that follows a text a dashboard button types is part of a paste.
            "tui.disable_paste_burst=true".to_owned(),
        ]
        .into_iter()
        .chain(
            self.effort
                .map(|effort| format!("model_reasoning_effort={}", quoted(effort))),
        );
        ["resume", "--no-daemon", "-a", "never"]
            .into_iter()
            .map(str::to_owned)
            .chain(self.access.flags())
            .chain(self.base)
            .chain(configs(settings))
            .chain(model)
            .chain(["--".to_owned(), self.thread.to_owned()])
            .chain(self.message.map(str::to_owned))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use rexomp_store::paths::StateDir;
    use toml_edit::DocumentMut;

    use super::{Access, HOOK_COUNT, SubRights, Trusted, Tui, base, quoted};

    fn parsed(flags: &[String]) -> DocumentMut {
        let text: String = flags
            .windows(2)
            .filter(|pair| pair[0] == "-c")
            .map(|pair| format!("{}\n", pair[1]))
            .collect();
        text.parse().unwrap()
    }

    #[test]
    fn a_toml_parser_reads_any_prompt_back() {
        let prompt = "He said \"hi\"\r\n\ttab \\n C:\\x 'q' '''\"\"\" 🚀 é {{slug}} $(id) `x` \u{7f}\u{1b}[0m\u{0}\u{85}";
        let text = format!("v = {}", quoted(prompt));
        assert_eq!(text.lines().count(), 1);
        assert!(!text.contains('\u{7f}') && text.contains('🚀'));
        let doc: DocumentMut = text.parse().unwrap();
        assert_eq!(doc["v"].as_str(), Some(prompt));
    }

    #[test]
    fn hooks_carry_the_quoted_binary_their_failure_policy_and_their_trust() {
        let trusted = [Trusted {
            key: "/<session-flags>/config.toml:stop:0:0".to_owned(),
            hash: "sha256:ab".to_owned(),
        }];
        let doc = parsed(&base(
            Path::new("/a \"b\"/repo"),
            Path::new("/it's/rexomp"),
            &trusted,
        ));
        let hooks = &doc["hooks"];
        assert_eq!(hooks.as_inline_table().unwrap().len(), HOOK_COUNT + 1);
        let hook = |event: &str| &hooks[event][0]["hooks"][0];
        assert_eq!(
            hook("PreToolUse")["command"].as_str(),
            Some("'/it'\\''s/rexomp' _codex-hook")
        );
        assert_eq!(hook("PreToolUse")["onFailure"].as_str(), Some("block"));
        assert!(hook("Stop").get("onFailure").is_none());
        assert_eq!(
            hook("UserPromptSubmit")["additionalContextLimit"].as_integer(),
            Some(0)
        );
        assert_eq!(
            hooks["state"][trusted[0].key.as_str()]["trusted_hash"].as_str(),
            Some("sha256:ab")
        );
        assert_eq!(
            doc["projects"]["/a \"b\"/repo"]["trust_level"].as_str(),
            Some("trusted")
        );
    }

    struct Repo {
        _tmp: tempfile::TempDir,
        main: PathBuf,
        worktree: PathBuf,
        dir: StateDir,
        config: PathBuf,
    }

    fn repo() -> Repo {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let (main, worktree) = (base.join("repo"), base.join("repo-x"));
        let own = main.join(".git/worktrees/repo-x");
        fs::create_dir_all(&own).unwrap();
        fs::create_dir_all(&worktree).unwrap();
        fs::write(own.join("commondir"), "../..\n").unwrap();
        fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", own.display()),
        )
        .unwrap();
        let dir = StateDir::new(base.join("state"));
        dir.create().unwrap();
        Repo {
            _tmp: tmp,
            main,
            worktree,
            dir,
            config: base.join("config"),
        }
    }

    #[test]
    fn a_worktree_opens_its_git_data_but_never_the_hooks_or_config() {
        let repo = repo();
        let git = repo.main.join(".git");
        let own: Vec<PathBuf> = [
            "worktrees/repo-x",
            "objects",
            "refs",
            "logs",
            "packed-refs",
            "packed-refs.lock",
        ]
        .map(|name| git.join(name))
        .to_vec();
        let access =
            |role: &str, cwd: &Path| Access::new(role, cwd, &repo.dir, &repo.config, false);
        let state = repo.dir.path().to_owned();
        assert_eq!(
            access("rexomp_tab", &repo.worktree),
            Access::Workspace([vec![state.clone()], own.clone()].concat())
        );
        assert_eq!(
            access("trigger", &repo.worktree),
            Access::Workspace([vec![state.clone(), repo.config.clone()], own].concat())
        );
        assert_eq!(
            access("rexomp_tab", &repo.main),
            Access::Workspace(vec![state.clone()]),
            "an in-place tab never commits"
        );
        for role in ["master", "ask", "setup", "dashboard", "trigger"] {
            assert_eq!(
                access(role, &repo.main),
                Access::ReadOnly(vec![state.clone(), repo.config.clone()]),
                "{role}"
            );
        }
        assert_eq!(
            Access::new("master", &repo.main, &repo.dir, &repo.config, true),
            Access::Full
        );
    }

    #[test]
    fn a_limited_sub_is_held_even_with_full_access_and_never_gets_the_state_dir() {
        let repo = repo();
        let filesystem = |rights: &SubRights| {
            let flags =
                Access::of_sub(rights, &repo.worktree, &repo.dir, &repo.config, true).flags();
            assert!(!flags.contains(&"-s".to_owned()));
            let table = parsed(&flags)["permissions"]["rexomp"]["filesystem"]
                .as_inline_table()
                .unwrap()
                .clone();
            assert!(!table.contains_key(repo.dir.path().to_str().unwrap()));
            table[repo.worktree.to_str().unwrap()]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(filesystem(&SubRights::ReadOnly), "read");
        let write = SubRights::Folder {
            folder: repo.worktree.clone(),
            git: SubRights::worktree_git(&repo.worktree).unwrap(),
            caller_sandboxed: true,
        };
        assert_eq!(filesystem(&write), "write");
        assert_eq!(
            Access::of_sub(
                &SubRights::Caller,
                &repo.worktree,
                &repo.dir,
                &repo.config,
                true
            ),
            Access::Full
        );
    }

    #[test]
    fn the_command_line_ends_with_the_thread_and_the_message() {
        let argv = |access: &Access, message| {
            Tui {
                base: Vec::new(),
                access,
                prompt: "You are\n\"it\"",
                model: Some("gpt-x"),
                effort: Some("high"),
                thread: "uuid",
                message,
            }
            .argv()
        };
        let workspace = argv(
            &Access::Workspace(vec!["/s t".into()]),
            Some("-v is broken"),
        );
        assert_eq!(workspace[..2], ["resume", "--no-daemon"]);
        assert_eq!(
            workspace[workspace.len() - 5..],
            ["-m", "gpt-x", "--", "uuid", "-v is broken"]
        );
        let doc = parsed(&workspace);
        assert_eq!(
            doc["developer_instructions"].as_str(),
            Some("You are\n\"it\"")
        );
        assert_eq!(doc["model_reasoning_effort"].as_str(), Some("high"));
        assert_eq!(doc["tui"]["disable_paste_burst"].as_bool(), Some(true));
        let sandbox = &doc["sandbox_workspace_write"];
        assert_eq!(sandbox["network_access"].as_bool(), Some(true));
        assert_eq!(sandbox["writable_roots"][0].as_str(), Some("/s t"));

        let read_only = argv(&Access::ReadOnly(vec!["/s t".into()]), None);
        assert!(!read_only.contains(&"-s".to_owned()));
        assert_eq!(read_only.last().map(String::as_str), Some("uuid"));
        let doc = parsed(&read_only);
        let profile = &doc["permissions"][doc["default_permissions"].as_str().unwrap()];
        assert_eq!(profile["extends"].as_str(), Some(":read-only"));
        assert_eq!(profile["filesystem"]["/s t"].as_str(), Some("write"));

        assert!(
            argv(&Access::Full, None)
                .windows(2)
                .any(|pair| pair == ["-s", "danger-full-access"])
        );
    }
}
