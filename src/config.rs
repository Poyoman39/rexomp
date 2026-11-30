use crate::{Result, git, run, zed};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

#[derive(Deserialize, Serialize)]
pub struct Config {
    pub notion: Option<Notion>,
    pub github: Option<Github>,
    pub run: Option<Run>,
    pub worktree: Option<Worktree>,
    pub editor: Option<Editor>,
    pub persona: Option<Persona>,
    pub assistant: Option<Assistant>,
    pub ui: Option<Ui>,
    pub screensaver: Option<Screensaver>,
    pub work: Option<Work>,
    pub preview: Option<Preview>,
    pub prompts: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub projects: BTreeMap<String, Project>,
}

#[derive(Deserialize, Serialize, Default)]
pub struct Project {
    pub notion: Option<Notion>,
    pub github: Option<Github>,
    pub run: Option<Run>,
    pub worktree: Option<Worktree>,
    pub editor: Option<Editor>,
    pub persona: Option<Persona>,
    pub assistant: Option<Assistant>,
    pub ui: Option<Ui>,
    pub screensaver: Option<Screensaver>,
    pub work: Option<Work>,
    pub preview: Option<Preview>,
    pub prompts: Option<BTreeMap<String, String>>,
}

#[derive(Deserialize, Serialize)]
pub struct Editor {
    pub command: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub struct Persona {
    pub name: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Default)]
pub struct Ui {
    pub button_style: Option<String>,
    pub icons: Option<bool>,
    #[serde(default)]
    pub main_tab_prefix: String,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(default)]
pub struct Screensaver {
    pub idle_minutes: u64,
}

impl Default for Screensaver {
    fn default() -> Screensaver {
        Screensaver { idle_minutes: 10 }
    }
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(default)]
pub struct Preview {
    pub refresh_seconds: u64,
    pub pr_cache_seconds: u64,
    pub width_percent: u8,
    pub slug_max_length: usize,
}

impl Default for Preview {
    fn default() -> Preview {
        Preview {
            refresh_seconds: 5,
            pr_cache_seconds: 30,
            width_percent: 40,
            slug_max_length: 40,
        }
    }
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(default)]
pub struct Work {
    pub refresh_seconds: u64,
    pub pr_cache_seconds: u64,
    pub width_percent: u8,
    pub max_commits: usize,
    pub task_pane_percent: u8,
}

impl Default for Work {
    fn default() -> Work {
        Work {
            refresh_seconds: 2,
            pr_cache_seconds: 30,
            width_percent: 40,
            max_commits: 3,
            task_pane_percent: 50,
        }
    }
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(default)]
pub struct Assistant {
    pub max_prepared: usize,
    pub notion_seconds: u64,
    pub slack_seconds: u64,
    pub notion: Option<Watch>,
    pub slack: Option<Slack>,
}

impl Default for Assistant {
    fn default() -> Assistant {
        Assistant {
            max_prepared: 2,
            notion_seconds: 5,
            slack_seconds: 60,
            notion: None,
            slack: None,
        }
    }
}

#[derive(Deserialize, Serialize, Clone)]
pub struct Watch {}

#[derive(Deserialize, Serialize, Clone)]
pub struct Slack {
    pub token: String,
    pub user: String,
}

#[derive(Clone, Default)]
pub struct Tuning {
    pub preview: Preview,
    pub work: Work,
    pub worktree: Worktree,
    pub assistant: Assistant,
    pub screensaver: Screensaver,
    pub ui: Ui,
    pub prompts: BTreeMap<String, String>,
    pub run: Option<Run>,
}

static TUNING: OnceLock<Tuning> = OnceLock::new();

pub fn tuning() -> &'static Tuning {
    TUNING.get_or_init(Tuning::default)
}

pub fn tune(config: Option<&Config>) {
    let _ = TUNING.set(Tuning {
        ui: config
            .and_then(|config| config.ui.clone())
            .unwrap_or_default(),
        preview: config
            .and_then(|config| config.preview.clone())
            .unwrap_or_default(),
        work: config
            .and_then(|config| config.work.clone())
            .unwrap_or_default(),
        worktree: config
            .and_then(|config| config.worktree.clone())
            .unwrap_or_default(),
        assistant: config
            .and_then(|config| config.assistant.clone())
            .unwrap_or_default(),
        screensaver: config
            .and_then(|config| config.screensaver.clone())
            .unwrap_or_default(),
        prompts: config
            .and_then(|config| config.prompts.clone())
            .unwrap_or_default(),
        run: config.and_then(|config| config.run.clone()),
    });
}

impl Config {
    pub fn editor(&self) -> String {
        self.editor
            .as_ref()
            .and_then(|editor| editor.command.clone())
            .unwrap_or_else(|| "zed".to_owned())
    }
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(default)]
pub struct Worktree {
    pub init: Option<Init>,
    pub tasks: Option<Tasks>,
    pub init_pane_percent: u8,
}

impl Default for Worktree {
    fn default() -> Worktree {
        Worktree {
            init: None,
            tasks: None,
            init_pane_percent: 50,
        }
    }
}

#[derive(Deserialize, Serialize, Clone)]
pub struct Init {
    pub zed_tasks: Option<PathBuf>,
}

#[derive(Deserialize, Serialize, Clone, Default)]
pub struct Tasks {
    pub zed_tasks: Option<PathBuf>,
    #[serde(default)]
    pub pinned: Vec<String>,
    #[serde(default)]
    pub list: Vec<zed::Task>,
}

#[derive(Deserialize, Serialize, Clone)]
pub struct Github {
    pub repo: String,
}

#[derive(Deserialize, Serialize, Clone)]
pub struct Run {
    pub command: String,
    pub url: String,
}

#[derive(Deserialize, Serialize, Clone)]
pub struct Notion {
    pub token: Option<String>,
    #[serde(default)]
    pub sources: Vec<Source>,
}

impl Notion {
    pub fn is_off(&self) -> bool {
        self.token.is_none() && self.sources.is_empty()
    }
}

#[derive(Deserialize, Serialize, Clone)]
pub struct Source {
    pub database: String,
    pub filter: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workflow: Vec<Workflow>,
}

#[derive(Deserialize, Serialize, Clone)]
pub struct Workflow {
    pub title_contains: Option<String>,
    pub on_start: Option<Start>,
    pub on_finish: Option<Finish>,
}

#[derive(Deserialize, Serialize, Clone)]
pub struct Start {
    pub set: Option<Value>,
}

#[derive(Deserialize, Serialize, Clone)]
pub struct Finish {
    #[serde(default)]
    pub require: Vec<String>,
    pub set: Option<Value>,
    pub set_by: Option<SetBy>,
    pub guide: Option<String>,
    #[serde(default)]
    pub comment_unless: Vec<String>,
}

#[derive(Deserialize, Serialize, Clone)]
pub struct SetBy {
    pub property: String,
    pub values: BTreeMap<String, Value>,
}

fn canonical(path: &str) -> PathBuf {
    let expanded = path
        .strip_prefix("~/")
        .and_then(|rest| Some(env::home_dir()?.join(rest)))
        .unwrap_or_else(|| PathBuf::from(path));
    expanded.canonicalize().unwrap_or(expanded)
}

fn resolve(config: Config, project: Option<&Path>) -> Config {
    let Config {
        notion,
        github,
        run,
        worktree,
        editor,
        persona,
        assistant,
        ui,
        screensaver,
        work,
        preview,
        prompts,
        projects,
    } = config;
    let entry = project
        .and_then(|project| {
            projects
                .into_iter()
                .find(|(key, _)| canonical(key) == project)
                .map(|(_, entry)| entry)
        })
        .unwrap_or_default();
    Config {
        notion: entry.notion.or(notion).map(|notion| {
            if notion.is_off() {
                notion
            } else {
                Notion {
                    token: env::var("REXOMP_NOTION_TOKEN").ok().or(notion.token),
                    ..notion
                }
            }
        }),
        worktree: entry.worktree.or(worktree),
        editor: entry.editor.or(editor),
        persona: entry.persona.or(persona),
        assistant: entry.assistant.or(assistant),
        ui: entry.ui.or(ui),
        screensaver: entry.screensaver.or(screensaver),
        work: entry.work.or(work),
        preview: entry.preview.or(preview),
        prompts: entry.prompts.or(prompts),
        github: entry.github.or(github),
        run: entry.run.or(run),
        projects: BTreeMap::new(),
    }
}

pub fn path() -> Result<PathBuf> {
    Ok(env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::home_dir().map(|home| home.join(".config")))
        .ok_or("no home directory")?
        .join("rexomp")
        .join("config.toml"))
}

pub fn load() -> Result<Option<Config>> {
    [
        env::current_dir().ok().map(|dir| dir.join(".rexomp.toml")),
        run("git", &["rev-parse", "--show-toplevel"])
            .ok()
            .map(|root| PathBuf::from(root.trim()).join(".rexomp.toml")),
        path().ok(),
    ]
    .into_iter()
    .flatten()
    .find(|path| path.is_file())
    .map(|path| {
        let config: Config = toml::from_str(&fs::read_to_string(&path)?)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        let project = git::root()
            .ok()
            .map(|root| root.canonicalize().unwrap_or(root));
        Ok(resolve(config, project.as_deref()))
    })
    .transpose()
}

pub fn write(config: &Config) -> Result<PathBuf> {
    let path = path()?;
    fs::create_dir_all(path.parent().ok_or("no config directory")?)?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .write_all(toml::to_string(config)?.as_bytes())?;
    Ok(path)
}
