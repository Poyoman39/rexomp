use std::fs;
use std::path::{Component, Path, PathBuf};

use clap::ValueEnum;

use crate::cli::sandbox;

const INTERNAL_SCHEMES: [&str; 11] = [
    "local", "agent", "history", "proc", "skill", "omp", "mcp", "help", "issue", "pr", "ssh",
];

#[derive(Clone, Copy, Default, ValueEnum)]
pub enum GuardAgent {
    #[default]
    Omp,
    Claude,
    Codex,
    Agy,
}

impl GuardAgent {
    fn config_dir(self) -> &'static str {
        match self {
            GuardAgent::Omp => ".omp",
            GuardAgent::Claude => ".claude",
            GuardAgent::Codex => ".codex",
            GuardAgent::Agy => ".gemini",
        }
    }

    fn config_label(self) -> &'static str {
        match self {
            GuardAgent::Omp => "omp's own config",
            GuardAgent::Claude => "Claude Code's own config",
            GuardAgent::Codex => "Codex's own config",
            GuardAgent::Agy => "Antigravity's own config",
        }
    }

    /// What the user types before a command's name.
    fn command_prefix(self) -> &'static str {
        match self {
            GuardAgent::Omp | GuardAgent::Claude | GuardAgent::Agy => "/",
            GuardAgent::Codex => "",
        }
    }
}

pub struct GuardScope {
    pub role: String,
    pub root: Option<PathBuf>,
    pub memory: PathBuf,
    pub cwd: PathBuf,
    pub slug: Option<String>,
    pub parent: Option<String>,
    pub config: Option<PathBuf>,
    pub home: Option<PathBuf>,
    pub agent: GuardAgent,
}

impl GuardScope {
    pub fn command_refusal(command: &str, agent: GuardAgent) -> Option<String> {
        if sandbox::is_limited_here() && Self::runs_rex(command) {
            return Some("rexomp: rex is refused in a subagent with limited rights: what it starts runs outside them. Run the command directly in your shell.".to_owned());
        }
        Self::opens_pane(command).then(|| match agent {
            GuardAgent::Omp => "rexomp: never open panes with rex split; run the command with a named bash call (the bash tool's name parameter) and rexomp opens it in its command column.".to_owned(),
            GuardAgent::Claude => "rexomp: never open panes with rex split; run the command with a background Bash call (the Bash tool's run_in_background parameter) and rexomp opens it in its command column.".to_owned(),
            GuardAgent::Codex => "rexomp: never open panes with rex split; run the command with rexomp term --label <name> -- <command> and rexomp opens it in its command column.".to_owned(),
            GuardAgent::Agy => "rexomp: never open panes with rex split; run the command with IsDaemon: true (run_command) and rexomp opens it in its command column.".to_owned(),
        })
    }

    pub fn write_refusal(&self, tool: &str, paths: &[String]) -> Option<String> {
        let prefix = self.agent.command_prefix();
        let repo = self
            .root
            .as_deref()
            .filter(|_| matches!(self.role.as_str(), "master" | "ask" | "trigger" | "setup"));
        if paths.is_empty() && tool != "generate_image" && repo.is_some() {
            return Some(format!(
                "rexomp {}: cannot tell which files this {tool} writes; refused.",
                self.role
            ));
        }
        let own = self
            .slug
            .as_deref()
            .filter(|_| self.role == "rexomp_tab")
            .map(|slug| {
                self.parent
                    .iter()
                    .fold(self.memory.join("summaries"), |dir, parent| {
                        dir.join(parent)
                    })
                    .join(format!("{slug}.md"))
            });
        let memory = Self::matching(paths, |path| {
            Self::inside_root(path, &self.memory, &self.cwd)
                && !own
                    .as_deref()
                    .is_some_and(|own| Self::inside_root(path, own, &self.cwd))
        });
        if !memory.is_empty() {
            return Some(format!(
                "rexomp: memory is written with rexomp memory put (keeps concurrent masters consistent): {memory}"
            ));
        }
        if self.role == "dashboard" {
            return self.dashboard_refusal(tool, paths);
        }
        let config = self.config.as_deref().map_or_else(String::new, |config| {
            Self::matching(paths, |path| Self::inside_root(path, config, &self.cwd))
        });
        if !config.is_empty() {
            return Some(format!(
                "rexomp: rexomp's config and project scripts change only through rexomp config set|unset|add|remove|undo and project script set|rm (validated, with history; {prefix}rx-config does it): {config}"
            ));
        }
        if let Some(home) = self.home.as_deref().filter(|_| self.role == "setup") {
            let agent_dir = home.join(self.agent.config_dir());
            let edits =
                Self::matching(paths, |path| Self::inside_root(path, &agent_dir, &self.cwd));
            if !edits.is_empty() {
                return Some(format!(
                    "rexomp setup: never edit {} ({edits}); print the exact lines for the user to add instead.",
                    self.agent.config_label()
                ));
            }
        }
        let repo = repo?;
        let inside = Self::matching(paths, |path| Self::inside_root(path, repo, &self.cwd));
        if inside.is_empty() {
            return None;
        }
        Some(match self.role.as_str() {
            "master" => format!(
                "rexomp master: no changes in the main checkout ({inside}); code changes go to a rexompTab ({prefix}rx-spawn)."
            ),
            "setup" => format!(
                "rexomp setup: never write the repository ({inside}); rexomp's settings live in its config dir, changed with rexomp config set and project script set."
            ),
            "trigger" => format!(
                "rexomp trigger: the trigger agent never writes the main checkout ({inside}). It edits only its PR's worktree; without one it is read-only (scratch files under /tmp)."
            ),
            _ => format!(
                "rexomp ask: no code changes in the main checkout ({inside}). Write scratch files under /tmp; a code change needs a rexompTab ({prefix}rx-spawn)."
            ),
        })
    }

    fn dashboard_refusal(&self, tool: &str, paths: &[String]) -> Option<String> {
        let allowed: Vec<PathBuf> = self
            .config
            .iter()
            .flat_map(|config| {
                [
                    config.join("dashboard").join(".staging"),
                    config.join("sources"),
                ]
            })
            .collect();
        if paths.is_empty() && tool != "generate_image" {
            return Some(format!(
                "rexomp dashboard: cannot tell which files this {tool} writes; refused."
            ));
        }
        let outside = Self::matching(paths, |path| {
            !allowed
                .iter()
                .any(|dir| Self::inside_root(path, dir, &self.cwd))
        });
        let shown = |index: usize, fallback: &str| {
            allowed
                .get(index)
                .map_or_else(|| fallback.to_owned(), |dir| dir.display().to_string())
        };
        (!outside.is_empty()).then(|| {
            format!(
                "rexomp dashboard: only the staged definition ({}) and source scripts ({}) may be written; refused: {outside}. Run rexomp dashboard check, then apply.",
                shown(0, "dashboard/.staging"),
                shown(1, "sources/")
            )
        })
    }

    fn matching(paths: &[String], keep: impl Fn(&str) -> bool) -> String {
        paths
            .iter()
            .map(String::as_str)
            .filter(|path| keep(path))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Whether `rex` is the program of one of the command's parts, not a word it is given.
    fn runs_rex(command: &str) -> bool {
        command
            .split([';', '&', '|', '(', ')', '`', '\n'])
            .filter_map(|part| {
                part.split_whitespace().find(|word| {
                    !word.contains('=')
                        && !matches!(*word, "env" | "exec" | "command" | "nohup" | "time")
                })
            })
            .any(|program| program == "rex" || program.ends_with("/rex"))
    }

    fn opens_pane(command: &str) -> bool {
        command.match_indices("rex").any(|(at, _)| {
            let after = &command[at + "rex".len()..];
            let rest = after.trim_start();
            command[..at]
                .chars()
                .next_back()
                .is_none_or(|before| before.is_whitespace() || ";&|(".contains(before))
                && rest.len() < after.len()
                && rest.strip_prefix("split").is_some_and(|tail| {
                    !tail.starts_with(|next: char| next.is_ascii_alphanumeric() || next == '_')
                })
        })
    }

    pub fn inside_root(path: &str, root: &Path, cwd: &Path) -> bool {
        let trimmed = path.trim();
        let path = match Self::scheme(trimmed).as_deref() {
            Some("file") => match Self::file_url_path(trimmed) {
                Some(path) => path,
                None => return true,
            },
            Some(scheme) if INTERNAL_SCHEMES.contains(&scheme) => return false,
            _ => trimmed.to_owned(),
        };
        let path = match std::env::home_dir().filter(|_| path == "~" || path.starts_with("~/")) {
            Some(home) => format!("{}{}", home.display(), &path[1..]),
            None => path,
        };
        let path = path
            .find(['*', '?', '[', '{'])
            .map_or(path.as_str(), |glob| &path[..glob]);
        let path = if path.is_empty() { "." } else { path };
        Self::real_path(&Self::resolved(&cwd.join(path))).starts_with(Self::real_path(root))
    }

    fn scheme(path: &str) -> Option<String> {
        let (scheme, _) = path.split_once("://")?;
        let mut chars = scheme.chars();
        (chars
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic())
            && chars.all(|next| next.is_ascii_alphanumeric() || "+.-".contains(next)))
        .then(|| scheme.to_ascii_lowercase())
    }

    fn file_url_path(url: &str) -> Option<String> {
        let rest = url.get("file://".len()..)?;
        let rest = rest.split(['?', '#']).next().unwrap_or_default();
        let (host, path) = rest.find('/').map_or((rest, "/"), |at| rest.split_at(at));
        if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
            return None;
        }
        if path.to_ascii_lowercase().contains("%2f") {
            return None;
        }
        let mut pieces = path.split('%');
        let head = pieces.next().unwrap_or_default().as_bytes().to_vec();
        let decoded = pieces.try_fold(head, |mut bytes, piece| {
            let hex = piece
                .get(..2)
                .filter(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            bytes.extend_from_slice(&piece.as_bytes()[2..]);
            Some(bytes)
        })?;
        String::from_utf8(decoded).ok()
    }

    pub fn resolved(path: &Path) -> PathBuf {
        path.components()
            .fold(PathBuf::new(), |mut resolved, component| {
                match component {
                    Component::ParentDir => {
                        resolved.pop();
                    }
                    Component::CurDir => {}
                    other => resolved.push(other),
                }
                resolved
            })
    }

    fn real_path(path: &Path) -> PathBuf {
        path.ancestors().find(|head| head.exists()).map_or_else(
            || path.to_path_buf(),
            |head| {
                let real = fs::canonicalize(head).unwrap_or_else(|_| head.to_path_buf());
                match path.strip_prefix(head) {
                    Ok(tail) if !tail.as_os_str().is_empty() => real.join(tail),
                    _ => real,
                }
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{GuardAgent, GuardScope};

    struct Fixture {
        _tmp: tempfile::TempDir,
        base: PathBuf,
        root: PathBuf,
        memory: PathBuf,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_path_buf();
        let root = base.join("repo");
        let memory = base.join("state").join("memory");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(memory.join("summaries")).unwrap();
        Fixture {
            _tmp: tmp,
            base,
            root,
            memory,
        }
    }

    fn scope(fixture: &Fixture, role: &str) -> GuardScope {
        GuardScope {
            role: role.to_owned(),
            root: Some(fixture.root.clone()),
            memory: fixture.memory.clone(),
            cwd: fixture.root.clone(),
            slug: None,
            parent: None,
            config: None,
            home: None,
            agent: GuardAgent::Omp,
        }
    }

    fn paths(paths: &[&Path]) -> Vec<String> {
        paths
            .iter()
            .map(|path| path.display().to_string())
            .collect()
    }

    fn refusal(scope: &GuardScope, path: impl AsRef<Path>) -> Option<String> {
        scope.write_refusal("write", &paths(&[path.as_ref()]))
    }

    fn refused(scope: &GuardScope, path: impl AsRef<Path>, part: &str) -> bool {
        refusal(scope, path).is_some_and(|reason| reason.contains(part))
    }

    #[test]
    fn inside_root_resolves_relative_glob_file_and_internal_paths() {
        let fixture = fixture();
        let root = &fixture.root;
        let inside = |path: &str| GuardScope::inside_root(path, root, root);
        assert!(inside("src/new.ts"));
        assert!(inside("src/**/*.ts"));
        assert!(inside(&format!("file://{}/x", root.display())));
        assert!(!inside("/tmp/scratch.md"));
        assert!(!inside("local://notes.md"));
        assert!(!inside("../repo-other/x"));
    }

    #[test]
    fn masters_and_asks_never_write_the_main_checkout() {
        let fixture = fixture();
        assert!(refused(
            &scope(&fixture, "master"),
            "a.ts",
            "rexomp master: no changes in the main checkout"
        ));
        assert!(refused(
            &scope(&fixture, "ask"),
            "a.ts",
            "rexomp ask: no code changes"
        ));
        assert_eq!(refusal(&scope(&fixture, "ask"), "/tmp/x.md"), None);
        assert_eq!(refusal(&scope(&fixture, "rexomp_tab"), "a.ts"), None);
        assert!(
            scope(&fixture, "ask")
                .write_refusal("ast_edit", &[])
                .is_some_and(|reason| reason.contains("cannot tell which files"))
        );
    }

    #[test]
    fn a_trigger_agent_never_writes_the_main_checkout_but_may_write_its_worktree() {
        let fixture = fixture();
        let trigger = GuardScope {
            cwd: fixture.base.join("worktrees").join("pr-1"),
            ..scope(&fixture, "trigger")
        };
        assert!(refused(
            &trigger,
            fixture.root.join("a.ts"),
            "rexomp trigger: the trigger agent never writes the main checkout"
        ));
        assert_eq!(refusal(&trigger, "a.ts"), None);
        assert!(refused(
            &trigger,
            fixture.memory.join("x.md"),
            "rexomp memory put"
        ));
    }

    #[test]
    fn memory_is_written_through_rexomp_memory_but_a_tab_may_write_its_summary() {
        let fixture = fixture();
        let summaries = fixture.memory.join("summaries");
        let tab = |slug: &str, parent: Option<&str>| GuardScope {
            slug: Some(slug.to_owned()),
            parent: parent.map(str::to_owned),
            ..scope(&fixture, "rexomp_tab")
        };
        assert!(refused(
            &tab("w1", None),
            fixture.memory.join("knowledge").join("x.md"),
            "rexomp memory put"
        ));
        assert_eq!(refusal(&tab("w1", None), summaries.join("w1.md")), None);
        assert!(refused(
            &tab("w2", None),
            summaries.join("w1.md"),
            "rexomp memory put"
        ));
        assert_eq!(
            refusal(&tab("c1", Some("w1")), summaries.join("w1").join("c1.md")),
            None
        );
        assert!(refused(
            &tab("c1", Some("w1")),
            summaries.join("c1.md"),
            "rexomp memory put"
        ));
        assert!(refused(
            &tab("c1", Some("w1")),
            summaries.join("w1").join("c2.md"),
            "rexomp memory put"
        ));
        assert!(refused(
            &scope(&fixture, "master"),
            fixture.memory.join("README.md"),
            "rexomp memory put"
        ));
    }

    #[test]
    fn the_setup_agent_writes_config_only_through_the_cli_never_the_repo_memory_or_agent_config() {
        let fixture = fixture();
        let config = fixture.base.join("config").join("rexomp");
        let home = fixture.base.join("home");
        let omp = home.join(".omp");
        let with = |role: &str| GuardScope {
            config: Some(config.clone()),
            home: Some(home.clone()),
            ..scope(&fixture, role)
        };
        let setup = with("setup");
        assert!(refused(
            &setup,
            config.join("config.toml"),
            "rexomp config set|unset|add|remove|undo"
        ));
        assert!(refused(
            &setup,
            config.join("projects").join("demo").join("init.sh"),
            "project script set"
        ));
        assert!(refused(
            &setup,
            omp.join("agent").join("config.yml"),
            "never edit omp's own config"
        ));
        assert!(refused(
            &setup,
            "package.json",
            "rexomp setup: never write the repository"
        ));
        assert!(refused(
            &setup,
            fixture.memory.join("x.md"),
            "rexomp memory put"
        ));
        assert_eq!(refusal(&setup, "/tmp/init.sh"), None);
        assert!(refused(
            &with("master"),
            config.join("config.toml"),
            "/rx-config"
        ));
        assert!(refused(
            &with("rexomp_tab"),
            config.join("config.toml"),
            "/rx-config"
        ));
        assert_eq!(refusal(&with("rexomp_tab"), omp.join("x")), None);
        let claude = GuardScope {
            agent: GuardAgent::Claude,
            ..with("setup")
        };
        let settings = home.join(".claude").join("settings.json");
        assert_eq!(
            refusal(&claude, &settings),
            Some(format!(
                "rexomp setup: never edit Claude Code's own config ({}); print the exact lines for the user to add instead.",
                settings.display()
            ))
        );
        assert_eq!(refusal(&claude, omp.join("agent").join("config.yml")), None);
        let codex = |role: &str| GuardScope {
            agent: GuardAgent::Codex,
            ..with(role)
        };
        assert!(refused(
            &codex("setup"),
            home.join(".codex").join("config.toml"),
            "never edit Codex's own config"
        ));
        assert_eq!(refusal(&codex("setup"), &settings), None);
        let agy = GuardScope {
            agent: GuardAgent::Agy,
            ..with("setup")
        };
        assert!(refused(
            &agy,
            home.join(".gemini").join("config").join("AGENTS.md"),
            "never edit Antigravity's own config"
        ));
        assert_eq!(refusal(&agy, &settings), None);
        assert!(refused(&codex("master"), "a.ts", "(rx-spawn)"));
        assert!(refused(
            &codex("rexomp_tab"),
            config.join("config.toml"),
            "; rx-config does it"
        ));
    }

    #[test]
    fn the_dashboard_agent_writes_only_its_staged_definition_and_source_scripts() {
        let fixture = fixture();
        let config = fixture.base.join("config").join("rexomp");
        let dashboard = GuardScope {
            config: Some(config.clone()),
            ..scope(&fixture, "dashboard")
        };
        assert_eq!(
            refusal(
                &dashboard,
                config
                    .join("dashboard")
                    .join(".staging")
                    .join("dashboard.toml")
            ),
            None
        );
        assert_eq!(
            refusal(&dashboard, config.join("sources").join("my-prs.sh")),
            None
        );
        assert!(refused(
            &dashboard,
            config.join("dashboard").join("dashboard.toml"),
            "only the staged definition"
        ));
        assert!(refused(&dashboard, config.join("config.toml"), "refused"));
        assert!(refused(&dashboard, "src/main.rs", "refused"));
        assert!(refused(&dashboard, "/tmp/x", "refused"));
    }

    #[test]
    fn rex_is_told_from_a_word_that_names_it() {
        for command in ["rex api call x", "cd a && FOO=1 rex run", "(/opt/bin/rex)"] {
            assert!(GuardScope::runs_rex(command), "{command}");
        }
        for command in ["rg rex src", "rexomp memory get", "git log --grep=rex"] {
            assert!(!GuardScope::runs_rex(command), "{command}");
        }
    }

    #[test]
    fn rex_split_is_refused_only_as_a_command_word() {
        let omp = |command: &str| GuardScope::command_refusal(command, GuardAgent::Omp);
        assert!(omp("rex split -- ls").is_some_and(|reason| reason.contains("named bash call")));
        assert!(omp("cd x && rex  split").is_some());
        assert!(omp("(rex split)").is_some());
        assert_eq!(omp("rex splitter"), None);
        assert_eq!(omp("myrex split"), None);
        assert_eq!(omp("rex list"), None);
        assert!(
            GuardScope::command_refusal("rex split", GuardAgent::Claude)
                .is_some_and(|reason| reason.contains("run_in_background"))
        );
        assert!(
            GuardScope::command_refusal("rex split", GuardAgent::Codex)
                .is_some_and(|reason| reason.contains("rexomp term --label <name> -- <command>"))
        );
        assert!(
            GuardScope::command_refusal("rex split", GuardAgent::Agy)
                .is_some_and(|reason| reason.contains("IsDaemon"))
        );
    }
}
