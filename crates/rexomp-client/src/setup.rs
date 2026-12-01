//! What the setup agent works with (§19): detection of what can be configured, and trial runs of
//! the project scripts. Detection only reads; trial runs happen only when the user asks.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rexomp_config::Config;
use rexomp_config::scripts::{ProjectScripts, ScriptName};
use rexomp_exec::{Cmd, Process, Runner};
use serde::Serialize;
use serde_json::Value;

/// The omp model roles rexomp uses.
pub const MODEL_ROLES: [&str; 4] = ["rexomp", "rexomp-worker", "rexomp-ask", "rexomp-setup"];

#[derive(Serialize, Debug, PartialEq)]
pub struct Detected {
    pub project: String,
    pub root: PathBuf,
    pub rexomp: RexompSide,
    /// `None` when there is no eclips config dir.
    pub eclips: Option<EclipsSide>,
    pub zed_create_worktree: Vec<ZedTask>,
    pub package_managers: Vec<PackageManager>,
    /// Untracked `.env*` files of the main checkout, which a new worktree lacks.
    pub env_files: Vec<String>,
    /// `None` when omp did not answer.
    pub omp_roles: Option<Vec<RoleState>>,
    /// The editor the Work pane opens, or why there is none.
    pub editor: EditorState,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct EditorState {
    /// `editor.command` as configured; empty when unset.
    pub command: String,
    pub resolved: Option<crate::editor::Editor>,
    pub problem: Option<String>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct RexompSide {
    pub user_name: String,
    pub language: String,
    pub config_file: PathBuf,
    pub project_config_file: PathBuf,
    pub scripts_dir: PathBuf,
    pub scripts: Vec<ScriptState>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct ScriptState {
    pub name: &'static str,
    pub path: PathBuf,
    pub present: bool,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct EclipsSide {
    pub config_file: Option<PathBuf>,
    pub user_name: Option<String>,
    pub language: Option<String>,
    pub scripts: Vec<EclipsScript>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct EclipsScript {
    pub name: &'static str,
    pub path: PathBuf,
    /// Same bytes as rexomp's script of that name.
    pub same_as_rexomp: bool,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct ZedTask {
    pub label: String,
    pub command: String,
    pub args: Vec<String>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct PackageManager {
    pub file: String,
    pub tool: String,
    pub install: String,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct RoleState {
    pub role: &'static str,
    pub present: bool,
}

/// Where detection looks.
pub struct DetectInput<'a> {
    pub project: &'a str,
    pub root: &'a Path,
    pub config: &'a Config,
    pub config_home: &'a Path,
    pub scripts: &'a ProjectScripts,
    pub runner: &'a dyn Runner,
    pub deadline: Duration,
}

pub struct Detect;

impl Detect {
    pub fn run(input: &DetectInput<'_>) -> Detected {
        let user = input.config.user();
        let rexomp_dir = input.config_home.join("rexomp");
        let scripts = ScriptName::ALL
            .into_iter()
            .map(|script| {
                let path = input.scripts.file(script).file().to_path_buf();
                ScriptState {
                    name: script.name(),
                    present: path.is_file(),
                    path,
                }
            })
            .collect();
        Detected {
            project: input.project.to_owned(),
            root: input.root.to_path_buf(),
            rexomp: RexompSide {
                user_name: user.name,
                language: user.language,
                config_file: rexomp_dir.join("config.toml"),
                project_config_file: rexomp_dir
                    .join("projects")
                    .join(input.project)
                    .join("config.toml"),
                scripts_dir: input.scripts.dir().to_path_buf(),
                scripts,
            },
            eclips: Self::eclips(
                &input.config_home.join("eclips"),
                input.project,
                input.scripts,
            ),
            zed_create_worktree: Self::zed(&input.root.join(".zed").join("tasks.json")),
            package_managers: Self::package_managers(input.root),
            env_files: Self::env_files(input.root, input.runner, input.deadline),
            omp_roles: Self::roles(input.runner, input.deadline),
            editor: {
                let resolved = crate::editor::Editor::from_config(input.config);
                EditorState {
                    command: input.config.editor(),
                    problem: resolved.as_ref().err().cloned(),
                    resolved: resolved.ok(),
                }
            },
        }
    }

    fn eclips(dir: &Path, project: &str, scripts: &ProjectScripts) -> Option<EclipsSide> {
        if !dir.is_dir() {
            return None;
        }
        let config_file = Some(dir.join("config")).filter(|file| file.is_file());
        let text = config_file
            .as_ref()
            .and_then(|file| fs::read_to_string(file).ok())
            .unwrap_or_default();
        // eclips' config is `key=value` lines; the last one wins, as in eclips.
        let value = |key: &str| {
            text.lines()
                .filter(|line| !line.trim_start().starts_with('#'))
                .filter_map(|line| line.split_once('='))
                .filter(|(k, _)| k.trim() == key)
                .map(|(_, v)| v.trim().trim_matches('"').to_owned())
                .next_back()
                .filter(|v| !v.is_empty())
        };
        let scripts = ScriptName::ALL
            .into_iter()
            .filter_map(|script| {
                let path = dir.join("projects").join(project).join(script.file_name());
                let bytes = fs::read(&path).ok()?;
                let ours = fs::read(scripts.file(script).file()).ok();
                Some(EclipsScript {
                    name: script.name(),
                    same_as_rexomp: ours.as_deref() == Some(bytes.as_slice()),
                    path,
                })
            })
            .collect();
        Some(EclipsSide {
            user_name: value("user_name"),
            language: value("language"),
            config_file,
            scripts,
        })
    }

    /// Zed tasks that run when Zed creates a worktree (`"hooks": ["create_worktree"]`).
    fn zed(file: &Path) -> Vec<ZedTask> {
        let Some(tasks) = fs::read_to_string(file)
            .ok()
            .and_then(|text| json5::from_str::<Value>(&text).ok())
        else {
            return Vec::new();
        };
        tasks
            .as_array()
            .into_iter()
            .flatten()
            .filter(|task| {
                task["hooks"]
                    .as_array()
                    .is_some_and(|hooks| hooks.iter().any(|hook| hook == "create_worktree"))
            })
            .filter_map(|task| {
                let command = task["command"].as_str()?.to_owned();
                Some(ZedTask {
                    label: task["label"].as_str().unwrap_or(&command).to_owned(),
                    args: task["args"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|arg| arg.as_str().map(str::to_owned))
                        .collect(),
                    command,
                })
            })
            .collect()
    }

    fn package_managers(root: &Path) -> Vec<PackageManager> {
        const KNOWN: &[(&str, &str, &str)] = &[
            ("pnpm-lock.yaml", "pnpm", "pnpm install --frozen-lockfile"),
            ("yarn.lock", "yarn", "yarn install --frozen-lockfile"),
            ("bun.lock", "bun", "bun install --frozen-lockfile"),
            ("bun.lockb", "bun", "bun install --frozen-lockfile"),
            ("package-lock.json", "npm", "npm ci"),
            ("Cargo.lock", "cargo", "cargo fetch"),
            ("uv.lock", "uv", "uv sync"),
            ("poetry.lock", "poetry", "poetry install"),
            ("requirements.txt", "pip", "pip install -r requirements.txt"),
            ("Gemfile.lock", "bundler", "bundle install"),
            ("go.sum", "go", "go mod download"),
            ("composer.lock", "composer", "composer install"),
        ];
        KNOWN
            .iter()
            .filter(|(file, ..)| root.join(file).is_file())
            .map(|(file, tool, install)| PackageManager {
                file: (*file).to_owned(),
                tool: (*tool).to_owned(),
                install: (*install).to_owned(),
            })
            .collect()
    }

    fn env_files(root: &Path, runner: &dyn Runner, deadline: Duration) -> Vec<String> {
        let mut files: Vec<String> = fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().is_file())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.starts_with(".env"))
            .collect();
        files.sort();
        if files.is_empty() {
            return files;
        }
        let tracked = Cmd::new("git", deadline)
            .cwd(root)
            .args(["ls-files", "--"])
            .args(&files);
        let tracked: Vec<String> = runner
            .run(&tracked)
            .map(|out| out.stdout.lines().map(str::to_owned).collect())
            .unwrap_or_default();
        files.retain(|file| !tracked.contains(file));
        files
    }

    fn roles(runner: &dyn Runner, deadline: Duration) -> Option<Vec<RoleState>> {
        let cmd = Cmd::new("omp", deadline).args(["config", "get", "modelRoles", "--json"]);
        let output = runner.run(&cmd).ok().filter(|out| out.success())?;
        let value: Value = serde_json::from_str(&output.stdout).ok()?;
        let roles = value.get("value")?;
        Some(
            MODEL_ROLES
                .into_iter()
                .map(|role| RoleState {
                    role,
                    present: roles.get(role).is_some_and(|model| !model.is_null()),
                })
                .collect(),
        )
    }
}

/// Problems in `deploy.sh`'s output, against the eclips contract (E-D4).
pub struct DeployContract;

impl DeployContract {
    pub fn check(output: &str) -> Vec<String> {
        let value: Value = match serde_json::from_str(output.trim()) {
            Ok(value) => value,
            Err(error) => return vec![format!("not one JSON object: {error}")],
        };
        let mut problems = Vec::new();
        let mut need = |ok: bool, what: String| {
            if !ok {
                problems.push(what);
            }
        };
        need(
            value["prod"]["sha"].is_string(),
            "prod.sha: expected a string".to_owned(),
        );
        need(
            value["prod"]["deployedAt"].is_string(),
            "prod.deployedAt: expected an ISO date string".to_owned(),
        );
        need(
            value["ahead"].as_u64().is_some(),
            "ahead: expected a non-negative integer".to_owned(),
        );
        for (list, ci) in [("pending", true), ("deployed", false)] {
            let Some(prs) = value[list].as_array() else {
                need(false, format!("{list}: expected an array"));
                continue;
            };
            for (i, pr) in prs.iter().enumerate() {
                need(
                    pr["pr"].as_u64().is_some(),
                    format!("{list}[{i}].pr: expected a PR number"),
                );
                need(
                    pr["title"].is_string(),
                    format!("{list}[{i}].title: expected a string"),
                );
                if ci {
                    let state = pr["ci"].as_str().unwrap_or_default();
                    need(
                        ["ok", "running", "failed", "unknown"].contains(&state),
                        format!("{list}[{i}].ci: expected ok, running, failed or unknown"),
                    );
                }
                let Some(todos) = pr["todos"].as_array() else {
                    need(false, format!("{list}[{i}].todos: expected an array"));
                    continue;
                };
                for (j, todo) in todos.iter().enumerate() {
                    let at = format!("{list}[{i}].todos[{j}]");
                    need(!ci || todo.is_object(), format!("{at}: expected an object"));
                    if ci {
                        continue;
                    }
                    need(
                        todo["id"].is_string(),
                        format!("{at}.id: expected a stable string id"),
                    );
                    need(
                        todo["text"].is_string(),
                        format!("{at}.text: expected a string"),
                    );
                    let kind = todo["kind"].as_str().unwrap_or_default();
                    need(
                        ["migration", "indexes", "cron", "setup", "note"].contains(&kind),
                        format!("{at}.kind: expected migration, indexes, cron, setup or note"),
                    );
                }
            }
        }
        problems
    }
}

/// A trial run of a project script, outside any worker.
pub struct ScriptTrial<'a> {
    pub project: &'a str,
    pub root: &'a Path,
    pub script: &'a Path,
    pub deadline: Duration,
    pub git_deadline: Duration,
}

pub struct Trial {
    /// The script's exit code; `None` when it was stopped at the deadline.
    pub code: Option<i32>,
    pub output: String,
    /// The throwaway worktree, when kept.
    pub kept: Option<PathBuf>,
}

impl ScriptTrial<'_> {
    /// Runs the init in a throwaway worktree of HEAD, removed afterwards unless `keep`. Output is
    /// streamed through `line` as it comes.
    pub fn init(
        &self,
        runner: &dyn Runner,
        keep: bool,
        line: &mut dyn FnMut(&str),
    ) -> io::Result<Trial> {
        let base = std::env::temp_dir().join(format!("rexomp-init-test-{}", std::process::id()));
        let worktree = base.join(self.project);
        fs::create_dir_all(&base)?;
        let add = Cmd::new("git", self.git_deadline)
            .cwd(self.root)
            .args(["worktree", "add", "--quiet", "--detach"])
            .arg(&worktree)
            .arg("HEAD");
        let added = runner.run(&add).map_err(io::Error::other)?;
        if !added.success() {
            let _ = fs::remove_dir_all(&base);
            return Err(io::Error::other(format!(
                "git worktree add: {}",
                added.stderr.trim()
            )));
        }
        let result = self.run(&worktree, line);
        if keep {
            return result.map(|trial| Trial {
                kept: Some(worktree),
                ..trial
            });
        }
        let remove = Cmd::new("git", self.git_deadline)
            .cwd(self.root)
            .args(["worktree", "remove", "--force"])
            .arg(&worktree);
        let _ = runner.run(&remove);
        let _ = fs::remove_dir_all(&base);
        let prune = Cmd::new("git", self.git_deadline)
            .cwd(self.root)
            .args(["worktree", "prune"]);
        let _ = runner.run(&prune);
        result
    }

    /// Runs `deploy.sh` in the main checkout (it is read-only by contract) and returns its output.
    pub fn deploy(&self, line: &mut dyn FnMut(&str)) -> io::Result<Trial> {
        self.run(self.root, line)
    }

    /// Runs the script in its own process group with the init environment, until the deadline.
    fn run(&self, cwd: &Path, line: &mut dyn FnMut(&str)) -> io::Result<Trial> {
        use std::io::{BufRead, BufReader};
        use std::os::unix::process::CommandExt;

        let mut child = Command::new(self.script)
            .current_dir(cwd)
            .env("REXOMP_ROOT_PATH", self.root)
            .env("REXOMP_WORKTREE_PATH", cwd)
            .env("REXOMP_PROJECT", self.project)
            .env("REXOMP_SLUG", "init-test")
            .env("ECLIPS_ROOT_PATH", self.root)
            .env("ECLIPS_WORKTREE_PATH", cwd)
            .env("ECLIPS_SLUG", "init-test")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()?;
        let pgid = child.id();
        let (sender, receiver) = std::sync::mpsc::channel::<String>();
        let readers: Vec<_> = [
            child
                .stdout
                .take()
                .map(|out| Box::new(out) as Box<dyn io::Read + Send>),
            child
                .stderr
                .take()
                .map(|err| Box::new(err) as Box<dyn io::Read + Send>),
        ]
        .into_iter()
        .flatten()
        .map(|reader| {
            let sender = sender.clone();
            std::thread::spawn(move || {
                for text in BufReader::new(reader).lines().map_while(Result::ok) {
                    if sender.send(text).is_err() {
                        break;
                    }
                }
            })
        })
        .collect();
        drop(sender);
        let started = Instant::now();
        let mut output = String::new();
        let mut stopped = false;
        loop {
            match receiver.recv_timeout(Duration::from_millis(100)) {
                Ok(text) => {
                    line(&text);
                    output.push_str(&text);
                    output.push('\n');
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            }
            if !stopped && started.elapsed() >= self.deadline {
                stopped = true;
                let _ = Process::signal_group(pgid, libc::SIGTERM);
                std::thread::sleep(Duration::from_secs(2));
                let _ = Process::signal_group(pgid, libc::SIGKILL);
            }
        }
        // The pipes closed, but the script may still run: wait for it within the deadline too.
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if started.elapsed() >= self.deadline {
                stopped = true;
                let _ = Process::signal_group(pgid, libc::SIGKILL);
                break child.wait()?;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        for reader in readers {
            let _ = reader.join();
        }
        Ok(Trial {
            code: if stopped { None } else { status.code() },
            output,
            kept: None,
        })
    }
}

#[cfg(test)]
mod tests;
