use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rexomp_client::agent::{AgentChoice, ModelFlags, StartSettings};
use rexomp_client::core::CoreProcess;
use rexomp_client::lifecycle::ready::{READY, ReadyWorktree};
use rexomp_client::lifecycle::spawn::{SpawnArgs, SpawnCommand};
use rexomp_client::lifecycle::{Console, Ctx, Env, Failure};
use rexomp_client::plugins::{ClientPlugins, LocalServices, Where};
use rexomp_config::{Config, Loader, Sources};
use rexomp_domain::layout::SubagentLayout;
use rexomp_domain::ops::ClientInfo;
use rexomp_gh::GhCli;
use rexomp_git::{GitCli, GitDeadlines};
use rexomp_memory::Kit;
use rexomp_plugin::host::Plugins;
use rexomp_rex::RexCli;
use rexomp_store::clock::SystemClock;
use rexomp_store::overlay::Overlay;
use rexomp_store::paths::{Project, StateDir};

/// What a lifecycle command runs with: the project, its config and the ports.
pub struct Session {
    pub dir: StateDir,
    pub root: PathBuf,
    pub project: String,
    pub config: Config,
    pub home: Option<PathBuf>,
    pub config_home: PathBuf,
    /// Built-ins here, external plugins through the core while it is up (§16.6).
    pub plugins: Arc<Plugins>,
    pub plugin_services: Arc<LocalServices>,
    pub git: GitCli,
    pub gh: GhCli,
    rex: RexCli,
    client: ClientInfo,
    /// The environment's config overrides that new panes get.
    overrides: Vec<(String, String)>,
}

pub struct Spawn<'a> {
    pub slug: &'a str,
    pub brief: &'a Path,
    pub hand_over: &'a dyn Fn(String) -> Result<String, Failure>,
    pub branch: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub title: Option<&'a str>,
    pub start: StartSettings,
    pub issue: Option<&'a str>,
    pub base: Option<&'a str>,
    pub parent: bool,
    pub yes: bool,
}

impl Session {
    /// Works from a deleted cwd: `REXOMP_STATE` and `REXOMP_ROOT_PATH` (set in every pane) or
    /// the root recorded in the state find the project.
    pub fn open(dir: StateDir, client: ClientInfo) -> Result<Session, Failure> {
        let cwd = std::env::current_dir().ok();
        let root = std::env::var_os("REXOMP_ROOT_PATH")
            .map(PathBuf::from)
            .filter(|root| root.is_dir())
            .or_else(|| cwd.as_deref().and_then(Project::root))
            .or_else(|| {
                let state = Overlay::read(&dir, &Kit).ok()?.state;
                state.project.map(|project| PathBuf::from(project.root))
            })
            .ok_or_else(|| {
                Failure::new(1, "cannot find the project: run this inside its repository")
            })?;
        let project = Project::at(&root);
        let (sources, config) = Self::load(&root, &project.name)?;
        let timeouts = config.timeouts();
        let (plugins, plugin_services) = ClientPlugins::open(
            &Where {
                dir: &dir,
                root: &root,
                project: &project.name,
                config_dir: &sources.config_home.join("rexomp"),
                config: &config,
            },
            Arc::new(SystemClock),
        );
        Ok(Session {
            plugins,
            plugin_services,
            git: GitCli::new(GitDeadlines {
                local: timeouts.git,
                worktree: timeouts.git_worktree,
                fetch_interactive: timeouts.fetch_interactive,
                fetch_background: timeouts.fetch_background,
                git_status: timeouts.git_status,
            }),
            gh: GhCli::new(timeouts.gh),
            rex: RexCli::new(timeouts.rex),
            overrides: sources.passed_on(),
            home: sources.home.clone(),
            config_home: sources.config_home,
            project: project.name,
            config,
            root,
            dir,
            client,
        })
    }

    fn load(root: &Path, project: &str) -> Result<(Sources, Config), Failure> {
        let sources = Sources::from_process(Some(rexomp_config::Project {
            root: root.to_owned(),
            name: project.to_owned(),
        }))
        .ok_or_else(|| Failure::new(1, "no home directory"))?;
        let config = Loader::default()
            .load(&sources, Duration::from_millis(500))
            .config;
        Ok((sources, config))
    }

    /// The agent `role` runs under the config as it is now: the core outlives config changes.
    pub fn current_agent(&self, role: &str) -> Result<AgentChoice, Failure> {
        let (_, config) = Self::load(&self.root, &self.project)?;
        AgentChoice::resolve(&config, role, None)
    }

    /// The same for a new agent of `role`, with its model and effort.
    pub fn current_start(&self, role: &str) -> Result<StartSettings, Failure> {
        let (_, config) = Self::load(&self.root, &self.project)?;
        StartSettings::choose(&config, role, None, ModelFlags::default())
    }

    pub fn ctx(&self) -> Result<Ctx<'_>, Failure> {
        let var = |key: &str| std::env::var(key).ok().filter(|value| !value.is_empty());
        let bin =
            CoreProcess::binary().map_err(|e| Failure::new(1, format!("this executable: {e}")))?;
        let forward = [
            "PATH",
            "HOME",
            "XDG_STATE_HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "REXOMP_TEST_AGENT_CMD",
        ]
        .into_iter()
        .filter_map(|key| var(key).map(|value| (key.to_owned(), value)))
        .chain(self.overrides.iter().cloned())
        .collect();
        Ok(Ctx {
            dir: &self.dir,
            root: self.root.clone(),
            project: self.project.clone(),
            git: &self.git,
            gh: &self.gh,
            rex: &self.rex,
            kit: &Kit,
            clock: &SystemClock,
            client: self.client.clone(),
            env: Env {
                rex_block: var("REX_BLOCK"),
                role: var("REXOMP_ROLE"),
                slug: var("REXOMP_SLUG"),
                ask: var("REXOMP_ASK"),
                trigger: var("REXOMP_TRIGGER"),
                bin,
                forward,
                config_dir: self.config_home.join("rexomp"),
            },
            subagent_pane_percent: self.config.subagent_pane_percent(),
            subagent_layout: SubagentLayout::from_name(&self.config.subagent_layout())
                .unwrap_or_default(),
            plugins: &self.plugins,
            pause: std::thread::sleep,
        })
    }

    pub fn spawn(
        &self,
        ctx: &Ctx<'_>,
        spawn: &Spawn<'_>,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        let placement = self.config.placement(&self.root, self.home.as_deref());
        let place =
            |slug: &str, branch: &str| placement.path(&self.root, &self.project, slug, branch);
        let template = self.config.branch_template();
        let policy = format!("{:?}", self.config.location()).to_lowercase();
        SpawnCommand::run(
            ctx,
            &SpawnArgs {
                slug: spawn.slug,
                brief: spawn.brief,
                hand_over: spawn.hand_over,
                branch: spawn.branch,
                kind: spawn.kind,
                title: spawn.title,
                start: spawn.start.clone(),
                issue: spawn.issue,
                branch_template: &template,
                location_policy: &policy,
                placement: &place,
                base: spawn.base,
                parent: spawn.parent,
                yes: spawn.yes,
                ready_worktree: self.config.ready_worktree(),
                worktree: self.config.spawn_worktree(),
            },
            console,
        )
    }

    pub fn prepare_ready(&self, ctx: &Ctx<'_>) -> Result<(), Failure> {
        let path = self
            .config
            .placement(&self.root, self.home.as_deref())
            .path(&self.root, &self.project, READY, READY);
        ReadyWorktree::prepare(ctx, &path)
    }
}
