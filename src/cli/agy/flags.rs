//! agy's command line: everything rexomp needs goes through it, never through the user's settings.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use rexomp_store::paths::Project;
use serde_json::{Map, Value, json};

/// The main checkout, for the roles that must not change it: they run in agy's sandbox. A
/// rexompTab has none, since the sandbox refuses the commits of a worktree, and neither has a
/// trigger agent in its PR's worktree, nor a subagent, which `cli::sandbox` holds.
pub(super) fn protected(role: &str, cwd: &Path, root: &Path) -> Option<PathBuf> {
    let worktree = || Project::git_dir(cwd).is_some_and(|git| git.join("commondir").is_file());
    let free = matches!(role, "rexomp_tab" | "sub") || (role == "trigger" && worktree());
    (!free).then(|| root.to_owned())
}

/// The folders of the user's git config: agy's sandbox hides `~/.config`, and git fails on a file
/// of theirs that `~/.gitconfig` includes.
pub(super) fn git_configs(home: &Path, config_home: &Path) -> Vec<PathBuf> {
    let mut folders = vec![home.join(".config/git"), config_home.join("git")];
    folders.dedup();
    folders
}

/// The secret of this launch's local API.
pub(super) fn token() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// The user's own permission rules. `--settings` replaces a whole key, so rexomp's rules are added
/// to them.
pub(super) fn user_permissions(data: &Path) -> Result<Map<String, Value>, String> {
    let path = data.join("settings.json");
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    let settings: Value = serde_json::from_str(&text).map_err(|error| {
        format!(
            "cannot keep your agy permission rules, {} is not valid JSON: {error}",
            path.display()
        )
    })?;
    Ok(settings["permissions"]
        .as_object()
        .cloned()
        .unwrap_or_default())
}

pub(super) struct Tui<'a> {
    pub(super) token: &'a str,
    pub(super) cwd: &'a Path,
    pub(super) package: &'a Path,
    pub(super) protected: Option<&'a Path>,
    pub(super) git_configs: &'a [PathBuf],
    pub(super) permissions: Map<String, Value>,
    pub(super) model: Option<&'a str>,
    pub(super) effort: Option<&'a str>,
    pub(super) log: &'a Path,
    pub(super) conversation: &'a str,
    pub(super) message: Option<&'a str>,
}

impl Tui<'_> {
    /// `--no-server`: in agy's shared server, the commands of one pane could see another's
    /// environment.
    pub(super) fn argv(self) -> Vec<String> {
        let settings = self.settings().to_string();
        let package = self.package.display().to_string();
        let log = self.log.display().to_string();
        let token = format!("--csrf_token={}", self.token);
        [
            "--no-server",
            &token,
            "--add-dir",
            &package,
            "--settings",
            &settings,
            "--log-file",
            &log,
            "--dangerously-skip-permissions",
        ]
        .into_iter()
        .chain(self.protected.map(|_| "--sandbox"))
        .chain(
            [
                ("--model", self.model),
                ("--effort", self.effort),
                ("--conversation", Some(self.conversation)),
                ("-i", self.message),
            ]
            .into_iter()
            .filter_map(|(flag, value)| value.map(|value| [flag, value]))
            .flatten(),
        )
        .map(str::to_owned)
        .collect()
    }

    fn settings(&self) -> Value {
        let mut permissions = self.permissions.clone();
        let writes = std::iter::once(self.package).chain(self.protected);
        let mut deny = rules("write_file", writes.map(Path::to_owned));
        if self.protected.is_some() {
            let git = self.git_configs.iter();
            add(
                &mut permissions,
                "allow",
                rules("read_file", git.clone().cloned()),
            );
            // Git's own store of passwords. A deny wins over an allow.
            deny.extend(rules("read_file", git.map(|git| git.join("credentials"))));
        }
        add(&mut permissions, "deny", deny);
        json!({
            "trustedWorkspaces": [self.cwd, self.package],
            "permissions": permissions,
        })
    }
}

/// One rule per path, and one for where it leads when it is a link.
fn rules(tool: &str, paths: impl Iterator<Item = PathBuf>) -> Vec<Value> {
    paths
        .flat_map(|path| {
            let real = path.canonicalize().ok().filter(|real| *real != path);
            std::iter::once(path).chain(real)
        })
        .map(|path| json!(format!("{tool}({})", path.display())))
        .collect()
}

fn add(permissions: &mut Map<String, Value>, key: &str, rules: Vec<Value>) {
    let own = permissions.entry(key).or_insert_with(|| json!([]));
    if !own.is_array() {
        *own = json!([]);
    }
    if let Some(own) = own.as_array_mut() {
        own.extend(rules);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use serde_json::{Map, Value, json};

    use super::{Tui, git_configs, protected, token, user_permissions};

    fn argv(
        protected: Option<&Path>,
        permissions: &Value,
        message: Option<&str>,
    ) -> (Vec<String>, Value) {
        let mut argv = Tui {
            token: "t",
            cwd: Path::new("/w"),
            package: Path::new("/pkg"),
            protected,
            git_configs: &git_configs(Path::new("/h"), Path::new("/xdg")),
            permissions: permissions.as_object().cloned().unwrap_or_default(),
            model: message.map(|_| "m"),
            effort: message.map(|_| "low"),
            log: Path::new("/log"),
            conversation: "u",
            message,
        }
        .argv();
        let at = argv.iter().position(|arg| arg == "--settings").unwrap() + 1;
        let settings = serde_json::from_str(&argv.remove(at)).unwrap();
        (argv, settings)
    }

    const HEAD: [&str; 8] = [
        "--no-server",
        "--csrf_token=t",
        "--add-dir",
        "/pkg",
        "--settings",
        "--log-file",
        "/log",
        "--dangerously-skip-permissions",
    ];

    #[test]
    fn a_free_role_has_no_sandbox_and_only_the_package_denied() {
        let (args, settings) = argv(None, &json!({}), Some("- brief"));
        let tail = [
            "--model",
            "m",
            "--effort",
            "low",
            "--conversation",
            "u",
            "-i",
            "- brief",
        ];
        assert_eq!(args, [&HEAD[..], &tail].concat());
        assert_eq!(
            settings,
            json!({"trustedWorkspaces": ["/w", "/pkg"], "permissions": {"deny": ["write_file(/pkg)"]}})
        );
    }

    #[test]
    fn a_restricted_role_is_sandboxed_and_keeps_the_users_own_rules() {
        let own = json!({"allow": ["command(ls)"], "deny": ["read_file(/secret)"]});
        let (args, settings) = argv(Some(Path::new("/repo")), &own, None);
        assert_eq!(
            args,
            [&HEAD[..], &["--sandbox", "--conversation", "u"]].concat()
        );
        assert_eq!(
            settings["permissions"],
            json!({
                "allow": ["command(ls)", "read_file(/h/.config/git)", "read_file(/xdg/git)"],
                "deny": [
                    "read_file(/secret)",
                    "write_file(/pkg)",
                    "write_file(/repo)",
                    "read_file(/h/.config/git/credentials)",
                    "read_file(/xdg/git/credentials)",
                ],
            })
        );
    }

    #[test]
    fn only_a_rexomp_tab_and_a_trigger_in_a_worktree_are_free() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        let worktree = tmp.path().join("wt");
        let own = root.join(".git/worktrees/wt");
        fs::create_dir_all(&own).unwrap();
        fs::create_dir_all(&worktree).unwrap();
        fs::write(own.join("commondir"), "../..\n").unwrap();
        fs::write(
            worktree.join(".git"),
            format!("gitdir: {}\n", own.display()),
        )
        .unwrap();
        let of = |role: &str, cwd: &Path| -> Option<PathBuf> { protected(role, cwd, &root) };
        assert_eq!(of("rexomp_tab", &root), None);
        assert_eq!(of("trigger", &worktree), None);
        assert_eq!(of("sub", &root), None);
        for (role, cwd) in [
            ("trigger", &root),
            ("master", &root),
            ("ask", &worktree),
            ("setup", &root),
            ("dashboard", &root),
        ] {
            assert_eq!(of(role, cwd).as_ref(), Some(&root), "{role}");
        }
    }

    #[test]
    fn unreadable_user_settings_stop_the_launch_and_missing_ones_do_not() {
        let tmp = tempfile::tempdir().unwrap();
        let read = || user_permissions(tmp.path());
        assert_eq!(read(), Ok(Map::new()));
        let file = tmp.path().join("settings.json");
        fs::write(&file, r#"{"permissions":{"deny":["x"]}}"#).unwrap();
        assert_eq!(Value::from(read().unwrap()), json!({"deny": ["x"]}));
        fs::write(&file, "{ // mine").unwrap();
        assert!(read().unwrap_err().contains("settings.json"));
    }

    #[test]
    fn each_launch_has_its_own_token() {
        let first = token().unwrap();
        assert_eq!(first.len(), 64);
        assert_ne!(first, token().unwrap());
    }
}
