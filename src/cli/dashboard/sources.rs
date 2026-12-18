use std::collections::BTreeMap;
use std::fs;
use std::sync::PoisonError;
use std::time::Duration;

use rexomp_client::health::CoreHealth;
use rexomp_client::lifecycle::init::InitFiles;
use rexomp_client::lifecycle::ls::PrCache;
use rexomp_client::lifecycle::restart::RestartCommand;
use rexomp_client::term::{TermDir, TermState};
use rexomp_client::updates::{self, UpdateFiles};
use rexomp_domain::ports::{Pr, PrState};
use rexomp_domain::update::{Version, parse_version};
use rexomp_plugin::builtin::zed::Zed;
use rexomp_store::inbox::Inbox;
use rexomp_tui::data::SourceData;
use serde_json::{Value, json};

use super::host::DashHost;
use crate::cli::trigger::Listing;

impl DashHost {
    pub(super) fn triggers(listing: Listing) -> SourceData {
        let triggers = listing.triggers.into_iter().flat_map(|listed| {
            let record = json!({
                "id": listed.id,
                "source": listed.source,
                "action": listed.action,
                "every": listed.every,
                "file": listed.file,
                "last_run": listed.last_run_ms,
                "next_run": listed.next_run_ms,
                "error": listed.last_error,
                "seen": listed.seen,
                "fired": listed.fired,
            });
            std::iter::once(record).chain(listed.events.into_iter().map(|event| {
                json!({
                    "event_at": event.at_ms,
                    "event_title": event.title,
                    "event_target": event.target,
                })
            }))
        });
        let errors = listing.errors.into_iter().map(|broken| {
            json!({
                "id": broken.id,
                "file": broken.file,
                "error": broken.error,
            })
        });
        Self::records(triggers.chain(errors).collect())
    }

    pub(super) fn setup_new(seen: Option<&str>, upgraded: &[String]) -> SourceData {
        seen.map_or_else(SourceData::default, |seen| {
            let features = rexomp_tui::onboarding::get_new_features(
                seen,
                env!("CARGO_PKG_VERSION"),
                &crate::cli::onboard::get_key_pairs(),
            );
            let count = |kind: &str| {
                features
                    .iter()
                    .filter(|feature| feature.kind == kind)
                    .count()
            };
            let meta = json!({
                "seen": seen,
                "settings": count("setting"),
                "templates": count("template"),
            });
            let items = features
                .into_iter()
                .map(|feature| {
                    json!({
                        "group": if feature.kind == "setting" { "Settings" } else { "Templates" },
                        "name": feature.name,
                        "since": feature.since,
                        "description": feature.description,
                    })
                })
                .chain(upgraded.iter().map(|name| {
                    json!({
                        "group": "Upgraded templates",
                        "name": name,
                        "since": env!("CARGO_PKG_VERSION"),
                        "description": "Merged into your panel; `rexomp dashboard undo` restores the previous one",
                    })
                }))
                .collect::<Vec<_>>();
            SourceData {
                meta: Self::meta(meta).meta,
                ..Self::records(items)
            }
        })
    }

    pub(super) fn records(items: Vec<Value>) -> SourceData {
        SourceData {
            items: items
                .into_iter()
                .filter_map(|v| v.as_object().cloned())
                .collect(),
            ..SourceData::default()
        }
    }

    pub(super) fn meta(meta: Value) -> SourceData {
        SourceData {
            meta: meta.as_object().cloned().unwrap_or_default(),
            ..SourceData::default()
        }
    }

    pub(super) fn system_stats(&self) -> Result<SourceData, String> {
        let mut system = self
            .system
            .as_ref()
            .ok_or("system stats are unavailable on this machine")?
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        system.refresh_cpu_usage();
        system.refresh_memory();
        let home = std::env::home_dir().unwrap_or_default();
        let disks = sysinfo::Disks::new_with_refreshed_list().map_err(|e| e.to_string())?;
        let ssd = disks
            .iter()
            .filter(|disk| home.starts_with(disk.mount_point()))
            .max_by_key(|disk| disk.mount_point().as_os_str().len())
            .map_or(0, |disk| {
                Self::to_percent(
                    disk.total_space().saturating_sub(disk.available_space()),
                    disk.total_space(),
                )
            });
        let fields = json!({
            "cpu": system.global_cpu_usage() as u64,
            "ram": Self::to_percent(system.used_memory(), system.total_memory()),
            "ssd": ssd,
        });
        Ok(SourceData {
            items: Self::records(vec![fields.clone()]).items,
            ..Self::meta(fields)
        })
    }

    fn to_percent(used: u64, total: u64) -> u64 {
        used.saturating_mul(100).checked_div(total).unwrap_or(0)
    }

    pub(super) fn prs(&self) -> BTreeMap<String, Option<Pr>> {
        PrCache::read_or_refresh(&self.dir, &self.bin, &self.root)
    }

    pub(super) fn pr_state(prs: &BTreeMap<String, Option<Pr>>, branch: &str) -> Value {
        prs.get(branch)
            .and_then(Option::as_ref)
            .map_or(Value::Null, |pr| Value::from(pr.state.as_str()))
    }

    pub(super) fn get_pr_number(prs: &BTreeMap<String, Option<Pr>>, branch: &str) -> Value {
        prs.get(branch)
            .and_then(Option::as_ref)
            .map_or(Value::Null, |pr| Value::from(format!("#{}", pr.number)))
    }

    /// An init dir without a log is a project without an init script.
    pub(super) fn read_init_state(&self, slug: &str) -> Option<&'static str> {
        let init = InitFiles::at(self.dir.path(), slug);
        init.log()
            .exists()
            .then(|| init.exit())
            .and_then(|exit| match exit {
                None => Some("init"),
                Some(0) => None,
                Some(_) => Some("init_failed"),
            })
    }

    /// The worktree's tasks: Zed's (`[worktree.tasks] zed_tasks`, else the worktree's
    /// `.zed/tasks.json`) and the config's own list; `pinned` ones get 1–9.
    pub(super) fn worktree_tasks(&self) -> Result<SourceData, String> {
        let rexomp_tab = self.rexomp_tab()?;
        let tasks = &self.tasks_config;
        // Zed's tasks come from the `zed` plugin: none when it is disabled.
        let plugins = self.plugins_now();
        let imported: Vec<Value> = if plugins.get("zed").is_ok() {
            let params = json!({ "worktree": rexomp_tab.worktree, "file": tasks.zed_tasks });
            plugins
                .fetch("zed", "tasks", params)
                .map_err(|e| e.to_string())?["items"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let name = |t: &Value| {
            t["label"]
                .as_str()
                .or(t["command"].as_str())
                .unwrap_or_default()
                .to_owned()
        };
        let own: Vec<String> = tasks.list.iter().map(name).collect();
        let (ran, idle): (Vec<Value>, Vec<Value>) = imported
            .into_iter()
            .filter(|t| !own.contains(&name(t)))
            .chain(tasks.list.iter().cloned())
            .filter(|t| t["command"].is_string())
            .map(|t| {
                let label = name(&t);
                let command = Zed::run_line(&t, &self.root, &rexomp_tab.worktree);
                let pin = tasks
                    .pinned
                    .iter()
                    .take(9)
                    .position(|p| *p == label)
                    .map(|i| i + 1);
                let term = TermDir::latest(&self.dir, &rexomp_tab.slug, &label);
                let (state, status) = match term.as_ref().and_then(TermDir::state) {
                    Some(TermState::Running) => (Some("running"), Some("running".to_owned())),
                    Some(TermState::Exited(0)) => (Some("success"), Some("done".to_owned())),
                    Some(TermState::Exited(code)) => (Some("failed"), Some(format!("exit {code}"))),
                    None => (None, None),
                };
                json!({
                    "label": label, "command": command, "pin": pin, "state": state, "status": status,
                    "term": term.map(|t| t.path().display().to_string()),
                })
            })
            .partition(|task| !task["state"].is_null());
        Ok(Self::records(ran.into_iter().chain(idle).collect()))
    }

    pub(super) fn memory(&self, id: &str) -> Result<SourceData, String> {
        let state = self.full_state()?;
        match id {
            "memory.open_questions" => Ok(SourceData {
                text: Some(
                    state
                        .memory
                        .get("open-questions.md")
                        .cloned()
                        .unwrap_or_default(),
                ),
                ..SourceData::default()
            }),
            "memory.recent" => {
                let since = std::time::SystemTime::now() - Duration::from_secs(7 * 86_400);
                let dir = self.dir.memory();
                let items = state
                    .memory
                    .iter()
                    .filter(|(path, _)| fs::metadata(dir.join(path)).and_then(|m| m.modified()).is_ok_and(|t| t >= since))
                    .map(|(path, content)| json!({"path": path, "title": content.lines().next().unwrap_or_default().trim_start_matches("# ")}))
                    .collect();
                Ok(Self::records(items))
            }
            _ => {
                let items = state
                    .memory
                    .iter()
                    .map(|(path, content)| json!({"path": path, "title": content.lines().next().unwrap_or_default().trim_start_matches("# ")}))
                    .collect();
                Ok(Self::records(items))
            }
        }
    }

    pub(super) fn pr_list(&self) -> Result<SourceData, String> {
        let prs: Vec<(String, Pr)> = self
            .prs()
            .into_iter()
            .filter_map(|(branch, pr)| Some((branch, pr?)))
            .collect();
        let open = prs
            .iter()
            .filter(|(_, pr)| pr.state == PrState::Open)
            .count();
        let items = prs
            .iter()
            .map(|(branch, pr)| json!({"branch": branch, "pr": pr.label()}))
            .collect();
        let mut data = Self::records(items);
        data.meta.insert("open".to_owned(), Value::from(open));
        Ok(data)
    }

    pub(super) fn inbox_pending(&self) -> Result<SourceData, String> {
        let items = Inbox::read_pending(&self.dir)
            .map_err(|e| e.to_string())?
            .iter()
            .filter_map(|message| serde_json::to_value(message).ok())
            .collect();
        Ok(Self::records(items))
    }

    pub(super) fn core_health(&self) -> Result<SourceData, String> {
        let health = CoreHealth::read(&self.dir);
        let latest = Self::get_latest(
            &updates::running(),
            UpdateFiles::from_env().and_then(|files| files.latest()),
            health.live.as_ref().map(|live| live.version.as_str()),
        );
        let fields = json!({
            "online": health.live.is_some(), "pending": health.pending, "banner": health.banner(),
            "held": Inbox::held_count(&self.dir).unwrap_or(0),
            "ready": Self::get_ready(self.dir.path()),
            "version": updates::VERSION, "latest": latest,
            "restart_waiting": RestartCommand::get_waiting(&self.dir),
        });
        Ok(SourceData {
            items: Self::records(vec![fields.clone()]).items,
            ..Self::meta(fields)
        })
    }

    fn get_ready(dir: &std::path::Path) -> &'static str {
        let status = std::fs::read(dir.join("ready").join("meta.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|meta| {
                meta.get("status")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
        match status.as_deref() {
            Some("ready") => "ready worktree",
            Some("preparing") => "preparing worktree",
            _ => "",
        }
    }

    pub(super) fn get_latest(
        running: &Version,
        checked: Option<Version>,
        core: Option<&str>,
    ) -> Option<String> {
        checked
            .into_iter()
            .chain(core.and_then(parse_version))
            .filter(|version| version > running)
            .max()
            .map(|version| version.to_string())
    }

    pub(super) fn sync_main(&self) -> Result<SourceData, String> {
        let value: Value = fs::read_to_string(self.dir.path().join("sync-main.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or(Value::Null);
        if value.is_null() {
            return Ok(SourceData::default());
        }
        let at = rexomp_tui::format::Format::apply("hm", &value["at"], 0);
        let short = |v: &Value| {
            v.as_str()
                .map(|s| s[..s.len().min(7)].to_owned())
                .unwrap_or_default()
        };
        let line = match value["result"].as_str() {
            Some("ok") | Some("updated") => format!(
                "[main ↻ {at} ✓ {}→{}]",
                short(&value["old"]),
                short(&value["new"])
            ),
            Some(result) => format!(
                "[main ↻ {at} {result}: {}]",
                value["reason"].as_str().unwrap_or_default()
            ),
            None => String::new(),
        };
        let mut data = Self::meta(value);
        data.meta.insert("line".to_owned(), Value::String(line));
        Ok(data)
    }
}
