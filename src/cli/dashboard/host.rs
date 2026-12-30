use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use rexomp_client::agent::AgentChoice;
use rexomp_client::plugins::{ClientPlugins, LocalServices, Where};
use rexomp_client::rpc::{Core, CoreLink};
use rexomp_client::updates;
use rexomp_config::SetupProgress;
use rexomp_core::session::Session;
use rexomp_domain::ports::{Git, WorktreeEntry};
use rexomp_domain::state::{RexompTab, State};
use rexomp_domain::update::{Version, parse_version};
use rexomp_exec::{Cmd, Runner, System};
use rexomp_gh::GhCli;
use rexomp_git::GitCli;
use rexomp_memory::Kit;
use rexomp_plugin::api::DataList;
use rexomp_plugin::host::Plugins;
use rexomp_proto::rpc::{AgentStatus, ClientHello, PluginInvalidate, notification, topic};
use rexomp_rex::RexCli;
use rexomp_store::clock::SystemClock;
use rexomp_store::files::{DOCS, FileStamp, StateFiles};
use rexomp_store::overlay::Overlay;
use rexomp_store::paths::StateDir;
use rexomp_tui::button::Look;
use rexomp_tui::dashboard::Request;
use rexomp_tui::data::SourceData;
use rexomp_tui::shell::{self, Host};
use serde_json::{Value, json};

use super::cache::{Backoff, Memo, Tails};
use super::git::Branch;
use super::subagents;
use super::tiles::Tiles;
use super::watch::{Roots, Spacing};
use crate::cli::shared::Shared;
use crate::cli::trigger::TriggerCli;

/// A plugin source with no `refresh_every` hint.
const PLUGIN_EVERY: Duration = Duration::from_secs(60);
const VERSION_DEADLINE: Duration = Duration::from_secs(2);
/// Agents at work change the state many times a second at worst; each refetch costs CPU.
const STATE_GAP: Duration = Duration::from_secs(2);
/// The panel of subagents fetches one cheap source, and answers the user's keys through it.
const PANEL_GAP: Duration = Duration::from_millis(250);
const LISTEN: Duration = Duration::from_secs(60);

/// Built-in sources and action effects for a band.
pub(super) struct DashHost {
    pub(super) dir: StateDir,
    pub(super) root: PathBuf,
    pub(super) project: String,
    config_dir: PathBuf,
    pub(super) config_home: PathBuf,
    pub(super) bin: PathBuf,
    pub(super) view: String,
    pub(super) slug: Option<String>,
    /// The agent block the band belongs to, where its panes anchor.
    pub(super) anchor: Option<String>,
    pub(super) rex: RexCli,
    git_deadline: Duration,
    status_deadline: Duration,
    /// Keeps the last good config file when an edit breaks it.
    loader: std::sync::Mutex<rexomp_config::Loader>,
    /// `editor.command` resolved, or why it cannot run.
    pub(super) editor: Result<rexomp_client::editor::Editor, String>,
    pub(super) git: GitCli,
    pub(super) gh: GhCli,
    pub(super) tasks_config: TasksConfig,
    ask: bool,
    pub(super) tab_pr_emoji: bool,
    /// Per transcript: tokens and dollars so far.
    pub(super) usage: Tails<(u64, f64, Option<String>)>,
    /// Per transcript: the details of the last `todo` result.
    pub(super) todos: Tails<Option<Value>>,
    /// Per transcript: the last report written to `agent://…`.
    pub(super) reports: Tails<Option<String>>,
    /// Per transcript: the last assistant model, and the last `model_change`.
    pub(super) models: Tails<(Option<String>, Option<String>)>,
    /// omp names a subagent's effort at the top of its transcript only.
    pub(super) efforts: Tails<Option<String>>,
    /// The state without memory, shared by the sources of one fetch round.
    states: Memo<(), Stamps, Arc<State>>,
    /// The state with memory, for the sources that show it.
    full_states: Memo<(), Stamps, Arc<State>>,
    /// The core's `agent.status`, shared by the sources of one fetch round.
    agents: Memo<(), (), Arc<AgentStatus>>,
    /// `git status --porcelain=v2 --branch` per worktree, shared by `git.status` and
    /// `rexomp_tab.upstream`.
    pub(super) statuses: Backoff<PathBuf, StatusTag, Arc<str>, String>,
    pub(super) status_generation: Arc<AtomicU64>,
    watching: AtomicBool,
    /// `git.commits` per worktree, kept while HEAD and the base stay.
    pub(super) branches: Memo<PathBuf, String, Arc<Branch>>,
    /// `rexomp_tabs.worktrees`' diffstat against the worktree and commits behind the base.
    pub(super) stats: Memo<PathBuf, String, Arc<(String, u64)>>,
    /// The enabled plugins, rebuilt when `plugins.enabled` or the agents in use change.
    plugins: std::sync::Mutex<DashPlugins>,
    /// The shell's refetch, once it watches: plugin sources to fetch again now.
    refetch: Refetch,
    /// `data/list` answers, for refresh hints.
    lists: std::sync::Mutex<HashMap<String, DataList>>,
    pub(super) system: Option<Mutex<sysinfo::System>>,
    pub(super) window_label: Mutex<Option<String>>,
    pub(super) pr_feedbacks: Memo<u64, String, Value>,
    /// When the panel of subagents closes, in Unix ms; `u64::MAX` while it is needed.
    pub(super) closes_at: AtomicU64,
    /// Since when it is not needed any more, but for a finished sub that shows.
    pub(super) idle_since: AtomicU64,
    natives: std::sync::OnceLock<notify::RecommendedWatcher>,
    tiles: Option<Tiles>,
}

/// The shell's refetch, set once it watches.
pub(super) type Refetch = Arc<std::sync::OnceLock<Box<dyn Fn(String) + Send + Sync>>>;

type Stamps = [Option<FileStamp>; DOCS];

type StatusTag = ([Option<SystemTime>; 2], u64);

struct DashPlugins {
    enabled: Vec<String>,
    agents: Vec<&'static str>,
    plugins: Arc<Plugins>,
}

/// `[worktree.tasks]`: Zed's file, the pinned names (1–9), and own tasks.
#[derive(Default)]
pub(super) struct TasksConfig {
    pub(super) zed_tasks: Option<String>,
    pub(super) pinned: Vec<String>,
    pub(super) list: Vec<Value>,
}

impl TasksConfig {
    fn from(config: &rexomp_config::Config) -> TasksConfig {
        let tasks = config.worktree_tasks();
        TasksConfig {
            zed_tasks: tasks["zed_tasks"].as_str().map(str::to_owned),
            pinned: serde_json::from_value(tasks["pinned"].clone()).unwrap_or_default(),
            list: serde_json::from_value(tasks["list"].clone()).unwrap_or_default(),
        }
    }
}

impl DashHost {
    pub(super) fn new(
        session: &Session,
        ctx: &rexomp_client::lifecycle::Ctx<'_>,
        view: &str,
        slug: Option<String>,
    ) -> DashHost {
        let timeouts = session.config.timeouts();
        let host = DashHost {
            dir: session.dir.clone(),
            root: session.root.clone(),
            project: session.project.clone(),
            config_dir: session.config_home.join("rexomp"),
            config_home: session.config_home.clone(),
            bin: ctx.env.bin.clone(),
            view: view.to_owned(),
            slug,
            anchor: Shared::get_anchor_block(ctx).ok(),
            rex: RexCli::new(timeouts.rex),
            git_deadline: timeouts.git,
            status_deadline: timeouts.git_status,
            loader: std::sync::Mutex::new(rexomp_config::Loader::default()),
            editor: rexomp_client::editor::Editor::from_config(&session.config),
            git: session.git.clone(),
            gh: session.gh.clone(),
            tasks_config: TasksConfig::from(&session.config),
            ask: session.config.ask_enabled(),
            tab_pr_emoji: session.config.tab_pr_emoji(),
            usage: Tails::new(u64::MAX),
            todos: Tails::new(u64::MAX),
            reports: Tails::new(u64::MAX),
            models: Tails::new(256 * 1024),
            efforts: Tails::new(u64::MAX),
            states: Memo::new(Duration::from_secs(1)),
            full_states: Memo::new(Duration::from_secs(1)),
            agents: Memo::new(Duration::from_secs(1)),
            statuses: Backoff::new(
                Duration::from_secs(60),
                Duration::from_secs(60),
                Duration::from_secs(300),
            ),
            status_generation: Arc::default(),
            watching: AtomicBool::new(false),
            branches: Memo::new(Duration::MAX),
            stats: Memo::new(Duration::from_secs(60)),
            plugins: std::sync::Mutex::new(DashPlugins {
                enabled: session.config.plugins_enabled(),
                agents: AgentChoice::used(&session.config),
                plugins: Arc::clone(&session.plugins),
            }),
            refetch: Arc::default(),
            lists: std::sync::Mutex::new(HashMap::new()),
            window_label: Mutex::new(None),
            pr_feedbacks: Memo::new(Duration::MAX),
            closes_at: AtomicU64::new(u64::MAX),
            idle_since: AtomicU64::new(u64::MAX),
            natives: std::sync::OnceLock::new(),
            tiles: Tiles::locate(),
            system: sysinfo::System::new_with_specifics(
                sysinfo::RefreshKind::nothing()
                    .with_cpu(sysinfo::CpuRefreshKind::nothing().with_usage()),
            )
            .ok()
            .map(Mutex::new),
        };
        host.forward(&session.plugin_services);
        host
    }

    /// A plugin's `data/invalidate`, from a plugin run here, refetches in this band.
    fn forward(&self, services: &LocalServices) {
        let refetch = Arc::clone(&self.refetch);
        services.on_invalidate(move |plugin, source| {
            if let Some(refetch) = refetch.get() {
                refetch(format!("plugin:{plugin}/{source}"));
            }
        });
    }

    pub(super) fn plugins_now(&self) -> Arc<Plugins> {
        self.plugins
            .lock()
            .map(|p| Arc::clone(&p.plugins))
            .unwrap_or_else(|poisoned| Arc::clone(&poisoned.into_inner().plugins))
    }

    /// `$STATE/cache/plugins/<plugin>.panels.toml`: a plugin's suggested panels (§18.2).
    pub(super) fn fragment(dir: &StateDir, plugin: &str) -> PathBuf {
        dir.path()
            .join("cache")
            .join("plugins")
            .join(format!("{plugin}.panels.toml"))
    }

    /// Asks each enabled source plugin for its sources and panels, in the background: the
    /// fragments land as files, which the band's watch picks up.
    pub(super) fn refresh_fragments(self: &Arc<Self>) {
        let host = Arc::clone(self);
        std::thread::spawn(move || host.write_fragments());
    }

    pub(super) fn write_fragments(&self) {
        let plugins = self.plugins_now();
        let catalog = ClientPlugins::catalog(&self.config_dir);
        for entry in &catalog.entries {
            let file = Self::fragment(&self.dir, &entry.name);
            let panels = match plugins.data_list(&entry.name) {
                Ok(list) => {
                    let panels = list.default_panels.clone();
                    if let Ok(mut lists) = self.lists.lock() {
                        lists.insert(entry.name.clone(), list);
                    }
                    panels
                }
                Err(_) => None,
            };
            match panels.map(|text| rexomp_tui::migrate::upgrade(&text).unwrap_or(text)) {
                Some(text) if fs::read_to_string(&file).ok().as_deref() != Some(text.as_str()) => {
                    if let Some(parent) = file.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = fs::write(&file, text);
                }
                Some(_) => {}
                None => {
                    let _ = fs::remove_file(&file);
                }
            }
        }
    }

    /// Built-in sources derived from the state, fetched again on `state.changed`.
    const STATE_SOURCES: [&str; 14] = [
        "builtin:agent.subagents",
        "builtin:rexomp_tabs.active",
        "builtin:rexomp_tabs.worktrees",
        "builtin:rexomp_tabs.done_week",
        "builtin:masters",
        "builtin:triggers",
        "builtin:rexomp_tab.task",
        "builtin:rexomp_tab.tasks",
        "builtin:rexomp_tab.children",
        "builtin:rexomp_tab.pr",
        "builtin:memory.index",
        "builtin:memory.open_questions",
        "builtin:memory.recent",
        "builtin:core.health",
    ];

    /// `plugin.invalidate` and `state.changed` from the core, for as long as the band runs;
    /// reconnects with backoff. The panel of subagents also fetches on each connection, as it has
    /// no other refresh.
    fn follow_core(dir: StateDir, refetch: Refetch, is_panel: bool) {
        std::thread::spawn(move || {
            let mut backoff = Duration::from_secs(2);
            loop {
                let hello = ClientHello {
                    kind: "dashboard".to_owned(),
                    version: env!("CARGO_PKG_VERSION").to_owned(),
                    pid: std::process::id(),
                    role: None,
                    block: None,
                };
                if let Some(mut link) = CoreLink::connect(&dir, hello)
                    .and_then(|link| link.subscribe(&[topic::PLUGINS, topic::STATE], None))
                {
                    backoff = Duration::from_secs(2);
                    let mut state = Spacing::new(if is_panel { PANEL_GAP } else { STATE_GAP });
                    if is_panel {
                        state.ask(Instant::now());
                    }
                    loop {
                        let wait = state.wait(Instant::now()).unwrap_or(LISTEN);
                        // A zero timeout is an error for a socket.
                        let Ok(message) = link.next(wait.max(Duration::from_millis(1))) else {
                            break;
                        };
                        let Some(refetch) = refetch.get() else {
                            continue;
                        };
                        match message
                            .as_ref()
                            .and_then(|message| message.method.as_deref())
                        {
                            Some(notification::PLUGIN_INVALIDATE) => {
                                if let Some(about) =
                                    message.and_then(|message| message.params::<PluginInvalidate>())
                                {
                                    refetch(format!("plugin:{}/{}", about.plugin, about.source));
                                }
                            }
                            Some(notification::STATE_CHANGED) => state.ask(Instant::now()),
                            _ => {}
                        }
                        if state.take(Instant::now()) {
                            for id in Self::STATE_SOURCES {
                                refetch(id.to_owned());
                            }
                        }
                    }
                }
                std::thread::sleep(backoff);
                backoff = (backoff * 2).min(Duration::from_secs(30));
            }
        });
    }

    /// `plugin:<plugin>/<source>`, through the core when it hosts the plugin.
    fn plugin_source(&self, id: &str) -> Result<SourceData, String> {
        let (plugin, source) = id
            .strip_prefix("plugin:")
            .and_then(|rest| rest.split_once('/'))
            .ok_or_else(|| format!("bad source {id}: plugin:<plugin>/<source>"))?;
        let params = json!({ "view": self.view, "slug": self.slug });
        let value = self
            .plugins_now()
            .fetch(plugin, source, params)
            .map_err(|e| e.to_string())?;
        SourceData::parse(&value.to_string(), false)
    }

    /// Actions run in the rexompTab's worktree from a Work pane, in the project root otherwise.
    pub(super) fn run_cwd(&self) -> PathBuf {
        self.cwd(if self.slug.is_some() {
            "worktree"
        } else {
            "root"
        })
    }

    /// The state without memory, read once per fetch round while the state files stay.
    pub(super) fn state(&self) -> Result<Arc<State>, String> {
        self.states.get((), StateFiles::stamps(&self.dir), || {
            Overlay::read_state(&self.dir, &Kit)
                .map(|o| Arc::new(o.state))
                .map_err(|e| e.to_string())
        })
    }

    pub(super) fn full_state(&self) -> Result<Arc<State>, String> {
        self.full_states.get((), StateFiles::stamps(&self.dir), || {
            Overlay::read(&self.dir, &Kit)
                .map(|o| Arc::new(o.state))
                .map_err(|e| e.to_string())
        })
    }

    pub(super) fn agent_status(&self) -> Arc<AgentStatus> {
        let Ok(status) = self.agents.get((), (), || {
            Ok::<_, std::convert::Infallible>(Arc::new(
                Core::agent_status(&self.dir).unwrap_or_default(),
            ))
        });
        status
    }

    pub(super) fn rexomp_tab(&self) -> Result<RexompTab, String> {
        let slug = self
            .slug
            .as_deref()
            .ok_or("no rexompTab: run the Work pane with --slug")?;
        self.state()?
            .rexomp_tabs
            .iter()
            .find(|w| w.slug == slug)
            .cloned()
            .ok_or_else(|| format!("no rexompTab {slug}"))
    }

    pub(super) fn worktree_entries(&self) -> Vec<WorktreeEntry> {
        self.git.worktrees(&self.root).unwrap_or_default()
    }

    pub(super) fn git(&self, cwd: &Path, args: &[&str]) -> Result<String, String> {
        let out = System
            .run(&Cmd::git(self.status_deadline).cwd(cwd).args(args))
            .map_err(|e| e.to_string())?;
        if out.success() {
            Ok(out.stdout)
        } else {
            Err(out.stderr.trim().to_owned())
        }
    }

    pub(super) fn parse_newer_install(output: &str, running: &Version) -> Option<String> {
        output
            .split_whitespace()
            .nth(1)
            .and_then(parse_version)
            .filter(|installed| installed > running)
            .map(|installed| installed.to_string())
    }
}

impl Host for DashHost {
    fn builtin(&self, id: &str) -> Result<SourceData, String> {
        if id.starts_with("plugin:") {
            return self.plugin_source(id);
        }
        match id {
            "rexomp_tabs.active" => self.rexomp_tabs_active(),
            "rexomp_tabs.worktrees" => self.rexomp_tabs_worktrees(),
            "rexomp_tabs.done_week" => self.rexomp_tabs_done(),
            "prs" => self.pr_list(),
            "memory.index" | "memory.open_questions" | "memory.recent" => self.memory(id),
            "inbox.pending" => self.inbox_pending(),
            "core.health" => self.core_health(),
            "master" => Ok(Self::meta(json!({
                "block": self.anchor.as_ref().filter(|_| self.view == "master"),
                "ask": self.ask,
            }))),
            "masters" => {
                let items = self.state()?.masters.iter().map(|m| json!({"id": m.id, "window": m.window, "last_active_at": m.last_active_at})).collect();
                Ok(Self::records(items))
            }
            "sync_main" => self.sync_main(),
            "setup.new" => {
                let progress = SetupProgress::load(&self.config_home);
                Ok(Self::setup_new(
                    progress.seen.as_deref(),
                    &progress.upgraded,
                ))
            }
            "triggers" => Ok(Self::triggers(TriggerCli::listing(
                &self.config_dir,
                &self.project,
                &self.dir,
                self.state()?.session_started_at(),
            ))),
            "rexomp_tab.task" => self.rexomp_tab_task(),
            "agent.todo" => self.todo(),
            subagents::SOURCE => self.subagents(),
            "git.status" => self.git_status(),
            "git.commits" => self.git_commits(),
            "system.stats" => self.system_stats(),
            "rexomp_tab.pr" => self.rexomp_tab_pr(),
            "rexomp_tab.tasks" => self.worktree_tasks(),
            "rexomp_tab.upstream" => self.upstream(),
            "rexomp_tab.screenshots" => self.screenshots(),
            "rexomp_tab.children" => self.rexomp_tab_children(),
            other => Err(format!("unknown built-in source {other}")),
        }
    }

    fn every(&self, id: &str) -> Duration {
        if let Some((plugin, source)) = id.strip_prefix("plugin:").and_then(|r| r.split_once('/')) {
            return self
                .lists
                .lock()
                .ok()
                .and_then(|lists| {
                    lists
                        .get(plugin)?
                        .sources
                        .iter()
                        .find(|s| s.id == source)?
                        .refresh_every
                        .as_deref()
                        .and_then(rexomp_domain::duration::parse)
                })
                .unwrap_or(PLUGIN_EVERY);
        }
        match id {
            // On events only.
            subagents::SOURCE => Duration::from_secs(u32::MAX.into()),
            "prs" | "rexomp_tab.pr" => Duration::from_secs(60),
            "git.status" | "rexomp_tab.upstream" if self.watching.load(Ordering::Relaxed) => {
                Duration::from_secs(300)
            }
            "rexomp_tabs.active" | "rexomp_tabs.done_week" | "agent.todo" | "core.health" => {
                Duration::from_secs(2)
            }
            _ => Duration::from_secs(10),
        }
    }

    fn request(&self, request: &Request) -> Result<Option<String>, String> {
        match request {
            Request::Jump(target) => self.jump(target),
            Request::OpenUrl(url) => self.open_url(url),
            Request::Run {
                argv,
                pane,
                zoom,
                label,
            } => self.run_argv(argv, pane, zoom, label),
            Request::SendToMaster(text) => self.send_to_master(text),
            Request::SendToAgent { block, text } => Shared::send_to_agent(
                &self.rex,
                &self.dir,
                &format!("dashboard:{}", self.view),
                self.slug.as_deref(),
                block,
                text,
            ),
            Request::Copy(text) => shell::copy(text)
                .map(|()| Some("copied".to_owned()))
                .map_err(|e| e.to_string()),
            Request::EditDashboard => self.edit_dashboard(),
            Request::OpenEditor(path) => self.open_editor(path),
            Request::Quit => Ok(None),
            Request::ThenQuit(request) => self.request(request),
            Request::Plugin {
                action,
                item,
                confirmed,
            } => self.plugin_action(action, item, confirmed),
            Request::Refresh(_)
            | Request::ToggleFilter(_)
            | Request::StartFilter
            | Request::Select => Ok(None),
        }
    }

    fn source_env(&self) -> Vec<(String, String)> {
        let mut env = vec![
            ("REXOMP_PROJECT".to_owned(), self.project.clone()),
            (
                "REXOMP_ROOT_PATH".to_owned(),
                self.root.display().to_string(),
            ),
            (
                "REXOMP_STATE".to_owned(),
                self.dir.path().display().to_string(),
            ),
            ("REXOMP_SOURCE_PARAMS".to_owned(), "{}".to_owned()),
        ];
        if let Ok(rexomp_tab) = self.rexomp_tab() {
            if !rexomp_tab.in_place {
                env.push(("REXOMP_WORKTREE_PATH".to_owned(), rexomp_tab.worktree));
            }
            env.push(("REXOMP_SLUG".to_owned(), rexomp_tab.slug));
        }
        env
    }

    fn look(&self) -> (Look, Option<String>) {
        let Some(sources) = rexomp_config::Sources::from_process(Some(rexomp_config::Project {
            root: self.root.clone(),
            name: self.project.clone(),
        })) else {
            return (Look::default(), None);
        };
        let Ok(mut loader) = self.loader.lock() else {
            return (Look::default(), None);
        };
        let loaded = loader.load(&sources, Duration::from_millis(500));
        let (look, warning) = crate::cli::shared::Shared::look(&loaded.config);
        // The loader drops a value its schema refuses: say so rather than silently use the default.
        let refused = loaded
            .diagnostics
            .iter()
            .find(|d| {
                d.severity != rexomp_config::Severity::Note
                    && [
                        "button_style",
                        "button_compact",
                        "ui.icons",
                        "button_images",
                    ]
                    .iter()
                    .any(|key| d.message.contains(key))
            })
            .map(|d| format!("{}; buttons use {}", d.message, look.style.name()));
        (look, warning.or(refused))
    }

    fn plugins(&self) -> Vec<String> {
        let enabled = rexomp_config::Sources::from_process(Some(rexomp_config::Project {
            root: self.root.clone(),
            name: self.project.clone(),
        }))
        .and_then(|sources| {
            let mut loader = self.loader.lock().ok()?;
            Some(loader.load(&sources, Duration::from_millis(500)).config)
        });
        let Some(config) = enabled else {
            return self
                .plugins
                .lock()
                .map(|p| p.enabled.clone())
                .unwrap_or_default();
        };
        let enabled = config.plugins_enabled();
        let agents = AgentChoice::used(&config);
        if let Ok(mut current) = self.plugins.lock()
            && (current.enabled != enabled || current.agents != agents)
        {
            // The plugins this band runs follow the config.
            let (plugins, services) = ClientPlugins::open(
                &Where {
                    dir: &self.dir,
                    root: &self.root,
                    project: &self.project,
                    config_dir: &self.config_dir,
                    config: &config,
                },
                Arc::new(SystemClock),
            );
            self.forward(&services);
            let old = std::mem::replace(
                &mut *current,
                DashPlugins {
                    enabled: enabled.clone(),
                    agents,
                    plugins,
                },
            );
            std::thread::spawn(move || old.plugins.shutdown(Duration::from_secs(1)));
        }
        enabled
    }

    fn watch(&self, refetch: Box<dyn Fn(String) + Send + Sync>) {
        if self.refetch.set(refetch).is_ok() {
            let is_panel = self.view == subagents::VIEW;
            Self::follow_core(self.dir.clone(), Arc::clone(&self.refetch), is_panel);
            if is_panel && let Some(watcher) = self.watch_natives(Arc::clone(&self.refetch)) {
                let _ = self.natives.set(watcher);
            }
            if let Ok(rexomp_tab) = self.rexomp_tab()
                && Roots::watch(
                    Path::new(&rexomp_tab.worktree),
                    self.git_deadline,
                    Arc::clone(&self.status_generation),
                    Arc::clone(&self.refetch),
                )
                .is_ok()
            {
                self.watching.store(true, Ordering::Relaxed);
            }
        }
    }

    fn tiles(&self) -> HashMap<String, Vec<u8>> {
        self.tiles
            .as_ref()
            .map(|tiles| tiles.load(&System).clone())
            .unwrap_or_default()
    }

    fn is_over(&self) -> bool {
        self.view == subagents::VIEW && self.close_when_due()
    }

    fn get_newer_install(&self) -> Option<String> {
        let exe = std::env::current_exe().ok()?;
        let path = exe.to_str()?.trim_end_matches(" (deleted)");
        let out = System
            .run(&Cmd::new(path, VERSION_DEADLINE).arg("--version"))
            .ok()?;
        out.success()
            .then(|| Self::parse_newer_install(&out.stdout, &updates::running()))
            .flatten()
    }

    fn cwd(&self, kind: &str) -> PathBuf {
        match kind {
            "worktree" => self
                .rexomp_tab()
                .map_or_else(|_| self.root.clone(), |w| PathBuf::from(w.worktree)),
            "config" => self.config_dir.clone(),
            _ => self.root.clone(),
        }
    }
}
