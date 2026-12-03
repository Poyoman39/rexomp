//! Built-in `zed` (R-U3): Zed's `.zed/tasks.json` as the Work pane's tasks, and its
//! `create_worktree` tasks as the init of a new worktree when the project has no `init.sh`.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::api::{Context, InitCommand, Plugin, PluginError, method};
use crate::builtin::scripts::{INIT, ScriptFiles};
use crate::manifest::Manifest;

pub const MANIFEST: &str = r#"
name = "zed"
version = "1"
api = 1
description = "Zed: tasks.json in the Work pane, create_worktree tasks as the worktree init"
contributes = ["data", "init"]
"#;

pub struct Zed {
    manifest: Manifest,
    ctx: Context,
}

impl Zed {
    pub fn new(manifest: Manifest, ctx: Context) -> Zed {
        Zed { manifest, ctx }
    }

    fn read(file: &Path) -> Result<Vec<Value>, String> {
        match std::fs::read_to_string(file) {
            Ok(text) => json5::from_str(&text).map_err(|e| format!("{}: {e}", file.display())),
            Err(_) => Ok(Vec::new()),
        }
    }

    fn is_init(task: &Value) -> bool {
        task["hooks"]
            .as_array()
            .is_some_and(|hooks| hooks.iter().any(|h| h == "create_worktree"))
    }

    /// The tasks a rexompTab can run: every task but the worktree init ones.
    fn tasks(&self, params: &Value) -> Result<Value, String> {
        let file = match (params["file"].as_str(), params["worktree"].as_str()) {
            (Some(file), _) => self.ctx.root.join(file),
            (None, Some(worktree)) => Path::new(worktree).join(".zed").join("tasks.json"),
            (None, None) => self.ctx.root.join(".zed").join("tasks.json"),
        };
        let worktree = params["worktree"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| self.ctx.root.display().to_string());
        let items: Vec<Value> = Self::read(&file)?
            .into_iter()
            .filter(|t| !Self::is_init(t) && t["command"].is_string())
            .map(|mut t| {
                t["run"] = json!(Self::run_line(&t, &self.ctx.root, &worktree));
                t
            })
            .collect();
        let shown = file.strip_prefix(&self.ctx.root).unwrap_or(&file);
        Ok(json!({
            "shape": "records",
            "items": items,
            "meta": { "file": shown.display().to_string() },
        }))
    }

    pub fn run_line(task: &Value, main: &Path, worktree: &str) -> String {
        format!(
            "{}{}",
            Self::build_exports(main, worktree),
            Self::shell(task)
        )
    }

    fn build_exports(main: &Path, worktree: &str) -> String {
        let main = Self::single(&main.display().to_string());
        let root = Self::single(worktree);
        format!(
            "export ZED_MAIN_GIT_WORKTREE={main} ZED_WORKTREE_ROOT={root} REXOMP_MAIN_WORKTREE={main} REXOMP_WORKTREE_ROOT={root} && "
        )
    }

    fn single(text: &str) -> String {
        format!("'{}'", text.replace('\'', r"'\''"))
    }

    fn double(text: &str) -> String {
        format!(
            "\"{}\"",
            text.replace('\\', r"\\")
                .replace('"', "\\\"")
                .replace('`', "\\`")
        )
    }

    /// One task as rexomp 0.x ran it: in its cwd (else the worktree), with its env and args.
    fn shell(task: &Value) -> String {
        let exports: String = task["env"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some(format!("export {k}={} && ", Self::double(v.as_str()?))))
            .collect();
        let args: String = task["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| Some(format!(" {}", Self::double(a.as_str()?))))
            .collect();
        format!(
            "(cd {} && {exports}{}{args})",
            Self::double(task["cwd"].as_str().unwrap_or("$ZED_WORKTREE_ROOT")),
            task["command"].as_str().unwrap_or_default()
        )
    }

    /// Zed's `create_worktree` tasks as one init script, unless the project has `init.sh`.
    fn init(&self, rexomp_tab: &Value) -> Result<Vec<InitCommand>, String> {
        if ScriptFiles::of(&self.ctx).find(INIT).is_some() {
            return Ok(Vec::new());
        }
        let tasks: Vec<Value> = Self::read(&self.ctx.root.join(".zed").join("tasks.json"))?
            .into_iter()
            .filter(Self::is_init)
            .collect();
        if tasks.is_empty() {
            return Ok(Vec::new());
        }
        let exports = Self::build_exports(
            &self.ctx.root,
            rexomp_tab["worktree"].as_str().unwrap_or_default(),
        );
        let steps = tasks
            .iter()
            .map(|t| {
                let name = t["label"]
                    .as_str()
                    .or(t["command"].as_str())
                    .unwrap_or_default();
                format!(
                    "echo {} && {}",
                    Self::single(&format!("> {name}")),
                    Self::shell(t)
                )
            })
            .collect::<Vec<_>>()
            .join(" && ");
        let script = format!("{exports}{steps}");
        Ok(vec![InitCommand {
            label: "Zed create_worktree tasks".to_owned(),
            argv: vec!["/bin/sh".to_owned(), "-c".to_owned(), script],
            env: Default::default(),
            cwd: None,
            plugin: "zed".to_owned(),
        }])
    }
}

impl Plugin for Zed {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn call(&self, method: &str, params: Value, _: Duration) -> Result<Value, PluginError> {
        let failed = |e: String| PluginError::failed("zed", e);
        match method {
            method::DATA_LIST => Ok(json!({ "sources": [{ "id": "tasks", "shape": "records" }] })),
            method::DATA_FETCH => match params["source"].as_str() {
                Some("tasks") => self.tasks(&params["params"]).map_err(failed),
                other => Err(failed(format!("no source {}", other.unwrap_or_default()))),
            },
            method::INIT_COMMANDS => self
                .init(&params["rexomp_tab"])
                .map(|c| json!(c))
                .map_err(failed),
            method::INIT_CLEANUP => Ok(Value::Null),
            other => Err(PluginError::unsupported("zed", other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(tmp: &Path) -> Context {
        Context {
            project: "demo".to_owned(),
            root: tmp.join("demo"),
            state: tmp.join("state"),
            config: tmp.join("config"),
            worktrees: None,
        }
    }

    #[test]
    fn create_worktree_tasks_init_a_worktree_unless_init_sh_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let ctx = ctx(tmp.path());
        std::fs::create_dir_all(ctx.root.join(".zed")).unwrap();
        std::fs::write(
            ctx.root.join(".zed/tasks.json"),
            r#"[ // Zed allows comments
              { "label": "deps", "command": "pnpm", "args": ["install"], "hooks": ["create_worktree"] },
              { "label": "dev", "command": "pnpm dev" } ]"#,
        )
        .unwrap();
        let zed = Zed::new(Manifest::parse(MANIFEST).unwrap(), ctx.clone());
        let rexomp_tab = json!({ "rexomp_tab": { "worktree": "/wt/fix" } });
        let init = zed
            .call("init/commands", rexomp_tab.clone(), Duration::ZERO)
            .unwrap();
        let script = init[0]["argv"][2].as_str().unwrap();
        assert!(script.contains("ZED_WORKTREE_ROOT='/wt/fix'"), "{script}");
        assert!(
            script.ends_with("echo '> deps' && (cd \"$ZED_WORKTREE_ROOT\" && pnpm \"install\")"),
            "{script}"
        );
        let tasks = zed
            .call(
                "data/fetch",
                json!({ "source": "tasks", "params": {} }),
                Duration::ZERO,
            )
            .unwrap();
        assert_eq!(tasks["items"].as_array().unwrap().len(), 1);
        assert_eq!(tasks["items"][0]["label"], "dev");
        assert_eq!(tasks["meta"]["file"], ".zed/tasks.json");
        let main = ctx.root.display();
        assert_eq!(
            tasks["items"][0]["run"],
            format!(
                "export ZED_MAIN_GIT_WORKTREE='{main}' ZED_WORKTREE_ROOT='{main}' REXOMP_MAIN_WORKTREE='{main}' REXOMP_WORKTREE_ROOT='{main}' && (cd \"$ZED_WORKTREE_ROOT\" && pnpm dev)"
            )
        );
        std::fs::create_dir_all(ctx.project_config()).unwrap();
        std::fs::write(ctx.project_config().join(INIT), "true").unwrap();
        assert_eq!(
            zed.call("init/commands", rexomp_tab, Duration::ZERO)
                .unwrap(),
            json!([])
        );
    }

    #[test]
    fn run_line_keeps_each_arg_one_word() {
        let task =
            json!({ "command": "sh", "args": ["-c", "npm i --no-save && npm run storybook"] });
        assert_eq!(
            Zed::run_line(&task, Path::new("/main"), "/wt"),
            "export ZED_MAIN_GIT_WORKTREE='/main' ZED_WORKTREE_ROOT='/wt' REXOMP_MAIN_WORKTREE='/main' REXOMP_WORKTREE_ROOT='/wt' && (cd \"$ZED_WORKTREE_ROOT\" && sh \"-c\" \"npm i --no-save && npm run storybook\")"
        );
    }
}
