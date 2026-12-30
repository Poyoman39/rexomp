//! Model roles (§7.6, E-W10): `@role` is passed to omp only when omp knows that role.

use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use rexomp_exec::atomic::Atomic;
use rexomp_exec::{Cmd, Runner};
use serde_json::{Map, Value, json};

pub struct ModelRoles;

impl ModelRoles {
    /// The `--model` value for `configured`: an explicit model as is, a `@role` only if
    /// `omp config get modelRoles` lists it, else none (omp's default). The roles come from
    /// `cache` while it is fresh.
    pub fn model(
        runner: &dyn Runner,
        deadline: Duration,
        configured: &str,
        cache: &RolesCache,
    ) -> Option<String> {
        let configured = configured.trim();
        let Some(role) = configured.strip_prefix('@') else {
            return (!configured.is_empty()).then(|| configured.to_owned());
        };
        let roles = cache.get().or_else(|| {
            let roles = Self::ask(runner, deadline, &cache.cwd)?;
            cache.put(&roles);
            Some(roles)
        })?;
        roles
            .iter()
            .any(|known| known == role)
            .then(|| configured.to_owned())
    }

    pub fn known(runner: &dyn Runner, deadline: Duration) -> Option<Vec<String>> {
        Self::ask(runner, deadline, Path::new("."))
    }

    fn ask(runner: &dyn Runner, deadline: Duration, cwd: &Path) -> Option<Vec<String>> {
        let cmd = Cmd::new("omp", deadline)
            .args(["config", "get", "modelRoles", "--json"])
            .cwd(cwd);
        let output = runner.run(&cmd).ok().filter(|output| output.success())?;
        Self::roles(&output.stdout)
    }

    /// The roles set to a model, `None` when the output is not JSON.
    fn roles(json: &str) -> Option<Vec<String>> {
        let value = serde_json::from_str::<Value>(json).ok()?;
        Some(
            value
                .get("value")
                .and_then(Value::as_object)
                .map(|roles| {
                    roles
                        .iter()
                        .filter(|(_, model)| !model.is_null())
                        .map(|(role, _)| role.clone())
                        .collect()
                })
                .unwrap_or_default(),
        )
    }
}

/// Where omp keeps the user's settings and agents.
pub(super) fn agent_dir() -> PathBuf {
    std::env::var_os("PI_CODING_AGENT_DIR")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".omp/agent")))
        .unwrap_or_default()
}

/// The roles omp knew, by the state of the omp settings they were read with.
pub struct RolesCache {
    pub file: PathBuf,
    pub key: String,
    pub now_ms: u64,
    /// Where omp is asked: its project settings may set roles too.
    pub cwd: PathBuf,
}

impl RolesCache {
    /// Settings the key does not watch (overlays, profiles, other providers) are picked up
    /// after this.
    const TTL_MS: u64 = 10 * 60_000;

    /// The cache in `file` for omp run from `cwd`, keyed on omp's settings environment and the
    /// size and mtime of the global and project config files.
    pub fn new(file: PathBuf, cwd: &Path, now_ms: u64) -> RolesCache {
        let var = |key: &str| std::env::var(key).unwrap_or_default();
        let agent = agent_dir();
        let files = [
            agent.join("config.yml"),
            agent.join("config.yaml"),
            cwd.join(".omp/config.yml"),
            cwd.join(".omp/settings.json"),
        ];
        let stamps: Vec<String> = files
            .iter()
            .map(|file| {
                std::fs::metadata(file).map_or_else(
                    |_| "-".to_owned(),
                    |meta| {
                        let mtime = meta
                            .modified()
                            .ok()
                            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                            .map_or(0, |at| at.as_nanos());
                        format!("{}:{mtime}", meta.len())
                    },
                )
            })
            .collect();
        let key = format!(
            "{}|{}|{}|{}|{}",
            cwd.display(),
            var("PI_CODING_AGENT_DIR"),
            var("PI_CONFIG_DIR"),
            var("PI_CONFIG_FILES"),
            stamps.join(",")
        );
        RolesCache {
            file,
            key,
            now_ms,
            cwd: cwd.to_owned(),
        }
    }

    fn fresh(&self, entry: &Value) -> bool {
        entry
            .get("at")
            .and_then(Value::as_u64)
            .and_then(|at| self.now_ms.checked_sub(at))
            .is_some_and(|age| age < Self::TTL_MS)
    }

    fn load(&self) -> Map<String, Value> {
        std::fs::read_to_string(&self.file)
            .ok()
            .and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok())
            .unwrap_or_default()
    }

    fn get(&self) -> Option<Vec<String>> {
        let entry = self.load().remove(&self.key)?;
        if !self.fresh(&entry) {
            return None;
        }
        serde_json::from_value(entry.get("roles")?.clone()).ok()
    }

    /// Best effort: a cache that cannot be written only costs the next launch a call to omp.
    fn put(&self, roles: &[String]) {
        let mut entries = self.load();
        entries.retain(|_, entry| self.fresh(entry));
        entries.insert(
            self.key.clone(),
            json!({ "at": self.now_ms, "roles": roles }),
        );
        let Some(dir) = self.file.parent() else {
            return;
        };
        let _ = std::fs::create_dir_all(dir).and_then(|()| {
            Atomic::write_mode(
                dir,
                &self.file,
                Value::Object(entries).to_string().as_bytes(),
                0o644,
            )
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use rexomp_exec::{Cmd, ExecError, Output, Runner};

    use super::{ModelRoles, RolesCache};

    struct Omp {
        stdout: &'static str,
        runs: AtomicUsize,
    }

    impl Omp {
        fn new(stdout: &'static str) -> Omp {
            Omp {
                stdout,
                runs: AtomicUsize::new(0),
            }
        }
    }

    impl Runner for Omp {
        fn run(&self, _: &Cmd) -> Result<Output, ExecError> {
            self.runs.fetch_add(1, Ordering::Relaxed);
            Ok(Output {
                code: 0,
                stdout: self.stdout.to_owned(),
                stderr: String::new(),
            })
        }
    }

    const ROLES: &str =
        r#"{"key": "modelRoles", "value": {"default": "a/b", "rexomp-tab": "a/c", "x": null}}"#;
    const D: Duration = Duration::from_secs(5);

    fn cache(dir: &Path, key: &str, now_ms: u64) -> RolesCache {
        RolesCache {
            file: dir.join("cache/omp-roles.json"),
            key: key.to_owned(),
            now_ms,
            cwd: dir.to_owned(),
        }
    }

    #[test]
    fn a_role_is_used_only_when_omp_knows_it() {
        let dir = tempfile::tempdir().unwrap();
        let model = |omp: &Omp, configured: &str| {
            let _ = std::fs::remove_file(dir.path().join("cache/omp-roles.json"));
            ModelRoles::model(omp, D, configured, &cache(dir.path(), "k", 0))
        };
        assert_eq!(
            model(&Omp::new(ROLES), "@rexomp-tab").as_deref(),
            Some("@rexomp-tab")
        );
        assert_eq!(model(&Omp::new(ROLES), "@eclips-tab"), None);
        assert_eq!(model(&Omp::new(ROLES), "@x"), None);
        assert_eq!(model(&Omp::new("not json"), "@rexomp-tab"), None);
        assert_eq!(model(&Omp::new(ROLES), "opus").as_deref(), Some("opus"));
        assert_eq!(model(&Omp::new(ROLES), ""), None);
    }

    #[test]
    fn omp_is_asked_again_only_when_the_cache_is_missing_stale_or_for_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let omp = Omp::new(ROLES);
        let ask = |key: &str, now_ms: u64| {
            ModelRoles::model(&omp, D, "@rexomp-tab", &cache(dir.path(), key, now_ms))
        };
        assert_eq!(ask("k", 1_000).as_deref(), Some("@rexomp-tab"));
        assert_eq!(omp.runs.load(Ordering::Relaxed), 1, "miss");
        assert_eq!(ask("k", 1_000 + 599_999).as_deref(), Some("@rexomp-tab"));
        assert_eq!(omp.runs.load(Ordering::Relaxed), 1, "hit");
        assert_eq!(ask("other", 1_000).as_deref(), Some("@rexomp-tab"));
        assert_eq!(omp.runs.load(Ordering::Relaxed), 2, "the settings changed");
        assert_eq!(ask("k", 1_000 + 600_000).as_deref(), Some("@rexomp-tab"));
        assert_eq!(omp.runs.load(Ordering::Relaxed), 3, "stale");
        assert_eq!(ask("k", 1_000 + 600_000).as_deref(), Some("@rexomp-tab"));
        assert_eq!(omp.runs.load(Ordering::Relaxed), 3, "refreshed");
    }

    #[test]
    fn a_failed_answer_is_not_cached() {
        let dir = tempfile::tempdir().unwrap();
        let broken = Omp::new("not json");
        assert_eq!(
            ModelRoles::model(&broken, D, "@rexomp-tab", &cache(dir.path(), "k", 0)),
            None
        );
        let omp = Omp::new(ROLES);
        assert_eq!(
            ModelRoles::model(&omp, D, "@rexomp-tab", &cache(dir.path(), "k", 0)).as_deref(),
            Some("@rexomp-tab")
        );
        assert_eq!(omp.runs.load(Ordering::Relaxed), 1);
    }
}
