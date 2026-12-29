//! Reads the layers (§12.3) and merges them. A bad layer never blocks: it is skipped, or its last
//! good version is reused, with a diagnostic.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use toml::Spanned;
use toml::de::{DeTable, DeValue};

use crate::render;
use crate::schema::{self, Check, Diagnostic, Severity};
use crate::subagents::Subagents;
use crate::tree::{self, Layer, Node, Tree, Value};
use crate::views::{Config, Zed};

const DEFAULTS: &str = include_str!("defaults.toml");

/// Filesystem access of a load, faked in tests.
pub trait Files {
    fn read(&self, path: &Path) -> io::Result<String>;
    /// The real path, or `path` itself when it cannot be resolved.
    fn canonical(&self, path: &Path) -> PathBuf;
}

pub struct RealFiles;

impl Files for RealFiles {
    fn read(&self, path: &Path) -> io::Result<String> {
        std::fs::read_to_string(path)
    }

    fn canonical(&self, path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }
}

/// The project whose layers apply: `root` is the real path of the main checkout (§12.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub root: PathBuf,
    pub name: String,
}

/// Everything a load reads besides files.
#[derive(Clone, Debug)]
pub struct Sources {
    /// `$XDG_CONFIG_HOME`, else `~/.config`.
    pub config_home: PathBuf,
    pub home: Option<PathBuf>,
    pub project: Option<Project>,
    /// `REXOMP_*` environment variables.
    pub env: Vec<(String, String)>,
}

impl Sources {
    /// Sources of this process; `None` without a home directory.
    pub fn from_process(project: Option<Project>) -> Option<Sources> {
        let home = std::env::home_dir();
        let config_home = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| home.as_ref().map(|home| home.join(".config")))?;
        let env = std::env::vars_os()
            .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?)))
            .filter(|(key, _)| key.starts_with(ENV_PREFIX))
            .collect();
        Some(Sources {
            config_home,
            home,
            project,
            env,
        })
    }

    /// The environment overrides a new pane gets too, unchanged: those that hold a valid value of a
    /// known key, but for [`withheld`] ones.
    pub fn passed_on(&self) -> Vec<(String, String)> {
        sorted(&self.env)
            .into_iter()
            .filter(|(var, raw)| {
                let mut diagnostics = Vec::new();
                env_layer(var, raw, &mut diagnostics)
                    .is_some_and(|tree| diagnostics.is_empty() && !withheld(&tree, &mut Vec::new()))
            })
            .map(|(var, raw)| (var.to_owned(), raw.to_owned()))
            .collect()
    }

    pub fn global_file(&self) -> PathBuf {
        self.config_home.join("rexomp").join("config.toml")
    }

    pub fn project_dir(&self) -> Option<PathBuf> {
        let project = self.project.as_ref()?;
        Some(
            self.config_home
                .join("rexomp")
                .join("projects")
                .join(&project.name),
        )
    }

    /// The file layers, in merge order; the global per-project tables live in the global file.
    pub fn file_layers(&self) -> Vec<Layer> {
        let mut layers: Vec<Layer> = self
            .project
            .iter()
            .map(|project| Layer::Repo(project.root.join(".rexomp").join("config.toml")))
            .collect();
        layers.push(Layer::Global(self.global_file()));
        if let Some(dir) = self.project_dir() {
            layers.push(Layer::ProjectDir(dir.join("config.toml")));
        }
        layers
    }
}

const ENV_PREFIX: &str = "REXOMP_";

/// Keys, with all they hold, that a new pane reads from the files only. An agent sets variables in
/// its shell: passed on, these would let it widen what runs outside its own limits.
const FILES_ONLY: &[&[&str]] = &[
    // What the commands of a new Codex may write.
    &["agents", "codex", "sandbox"],
    // Programs the dashboard runs, outside any sandbox.
    &["editor", "command"],
    &["worktree", "tasks"],
    // Free-form, so it may hold a secret; it also names the plugins that run.
    &["plugins"],
];

/// Whether `tree`, found at `path`, holds a [`FILES_ONLY`] key, or one that looks secret: a pane's
/// command shows in the process list and is written to files. An override may be a whole table.
pub(crate) fn withheld<'t>(tree: &'t Tree, path: &mut Vec<&'t str>) -> bool {
    tree.iter().any(|(key, node)| {
        path.push(key);
        let found = render::is_secret(key)
            || FILES_ONLY.contains(&path.as_slice())
            || matches!(&node.value, Value::Table(table) if withheld(table, path));
        path.pop();
        found
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayerState {
    Loaded,
    Missing,
    /// The file does not parse; its last good version of this process was used.
    LastGood,
    /// The file does not parse and was skipped.
    Invalid,
    Unreadable(String),
}

#[derive(Clone, Debug)]
pub struct LayerStatus {
    pub layer: Layer,
    pub state: LayerState,
}

#[derive(Debug)]
pub struct Loaded {
    pub config: Config,
    pub layers: Vec<LayerStatus>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Loaded {
    pub fn errors(&self) -> usize {
        self.count(Severity::Error)
    }

    pub fn warnings(&self) -> usize {
        self.count(Severity::Warning)
    }

    fn count(&self, severity: Severity) -> usize {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == severity)
            .count()
    }
}

/// Loads the config, remembering the last good text of each file for later reloads.
#[derive(Default)]
pub struct Loader {
    last_good: HashMap<PathBuf, String>,
}

impl Loader {
    /// Never blocks longer than `deadline`: past it, the defaults are returned with a warning.
    pub fn load(&mut self, sources: &Sources, deadline: Duration) -> Loaded {
        let (sender, receiver) = mpsc::channel();
        let owned = sources.clone();
        let mut last_good = self.last_good.clone();
        thread::spawn(move || {
            let loaded = build(&owned, &RealFiles, &mut last_good);
            let _ = sender.send((loaded, last_good));
        });
        match receiver.recv_timeout(deadline) {
            Ok((loaded, last_good)) => {
                self.last_good = last_good;
                loaded
            }
            Err(_) => timed_out(sources, deadline),
        }
    }
}

fn timed_out(sources: &Sources, deadline: Duration) -> Loaded {
    let mut diagnostics = Vec::new();
    let tree = defaults(&mut diagnostics);
    diagnostics.push(Diagnostic {
        severity: Severity::Warning,
        origin: None,
        message: format!(
            "reading the config took over {} ms; using the defaults",
            deadline.as_millis()
        ),
    });
    Loaded {
        config: Config::new(tree, sources.project.clone(), Zed::default()),
        layers: Vec::new(),
        diagnostics,
    }
}

impl Config {
    pub fn defaults() -> Config {
        Config::new(defaults(&mut Vec::new()), None, Zed::default())
    }
}

pub(crate) fn defaults(diagnostics: &mut Vec<Diagnostic>) -> Tree {
    let mut check = Check {
        layer: Layer::Defaults,
        text: DEFAULTS,
        diagnostics,
    };
    match DeTable::parse(DEFAULTS) {
        Ok(table) => check.table(table.get_ref(), schema::ROOT, ""),
        Err(error) => {
            check.report(Severity::Error, None, format!("built-in defaults: {error}"));
            Tree::new()
        }
    }
}

/// Reads, validates and merges every layer.
pub fn build(
    sources: &Sources,
    files: &dyn Files,
    last_good: &mut HashMap<PathBuf, String>,
) -> Loaded {
    let mut diagnostics = Vec::new();
    let mut merged = defaults(&mut diagnostics);
    let mut layers = vec![LayerStatus {
        layer: Layer::Defaults,
        state: LayerState::Loaded,
    }];
    for layer in sources.file_layers() {
        let Some(path) = layer.file().map(Path::to_path_buf) else {
            continue;
        };
        let text = match files.read(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                layers.push(LayerStatus {
                    layer,
                    state: LayerState::Missing,
                });
                continue;
            }
            Err(error) => {
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    origin: Some(tree::Origin {
                        layer: layer.clone(),
                        at: None,
                    }),
                    message: format!("cannot read: {error}; layer skipped"),
                });
                layers.push(LayerStatus {
                    layer,
                    state: LayerState::Unreadable(error.to_string()),
                });
                continue;
            }
        };
        let state = match DeTable::parse(&text) {
            Ok(table) => {
                let file = File {
                    layer: &layer,
                    text: &text,
                    table: table.get_ref(),
                };
                file.merge_into(&mut merged, sources, files, &mut diagnostics);
                drop(table);
                last_good.insert(path, text);
                LayerState::Loaded
            }
            Err(error) => {
                let previous = last_good.get(&path);
                let fallback = if previous.is_some() {
                    "using its last good version"
                } else {
                    "file skipped"
                };
                Check {
                    layer: layer.clone(),
                    text: &text,
                    diagnostics: &mut diagnostics,
                }
                .report(
                    Severity::Error,
                    error.span().map(|span| span.start),
                    format!("invalid TOML: {}; {fallback}", error.message().trim()),
                );
                match previous.map(|previous| (previous, DeTable::parse(previous))) {
                    Some((previous, Ok(table))) => {
                        let file = File {
                            layer: &layer,
                            text: previous,
                            table: table.get_ref(),
                        };
                        file.merge_into(&mut merged, sources, files, &mut diagnostics);
                        LayerState::LastGood
                    }
                    _ => LayerState::Invalid,
                }
            }
        };
        layers.push(LayerStatus { layer, state });
    }
    for (var, raw) in sorted(&sources.env) {
        if let Some(tree) = env_layer(var, raw, &mut diagnostics) {
            tree::merge(&mut merged, tree);
        }
    }
    Subagents::report_incomplete(&merged, &mut diagnostics);
    let zed = sources
        .project
        .as_ref()
        .map(|project| Zed {
            project: zed_worktree_directory(
                files,
                &project.root.join(".zed").join("settings.json"),
            ),
            global: sources.home.as_ref().and_then(|home| {
                zed_worktree_directory(
                    files,
                    &home.join(".config").join("zed").join("settings.json"),
                )
            }),
        })
        .unwrap_or_default();
    Loaded {
        config: Config::new(merged, sources.project.clone(), zed),
        layers,
        diagnostics,
    }
}

/// One parsed file layer.
struct File<'a> {
    layer: &'a Layer,
    text: &'a str,
    table: &'a DeTable<'a>,
}

impl File<'_> {
    fn merge_into(
        &self,
        merged: &mut Tree,
        sources: &Sources,
        files: &dyn Files,
        diagnostics: &mut Vec<Diagnostic>,
    ) {
        let mut check = Check {
            layer: self.layer.clone(),
            text: self.text,
            diagnostics,
        };
        tree::merge(merged, check.table(self.table, schema::ROOT, ""));
        let Some((key, projects)) = self
            .table
            .iter()
            .find(|(key, _)| key.get_ref() == "projects")
        else {
            return;
        };
        let Layer::Global(file) = self.layer else {
            check.report(
                Severity::Warning,
                Some(key.span().start),
                "`projects` is only read from the global file, ignored".to_owned(),
            );
            return;
        };
        for project in project_tables(projects, file, self.text, sources, files, diagnostics) {
            tree::merge(merged, project);
        }
    }
}

/// Validates every `[projects."<path>"]` table and returns those naming this project, in file order.
fn project_tables(
    projects: &Spanned<DeValue<'_>>,
    file: &Path,
    text: &str,
    sources: &Sources,
    files: &dyn Files,
    diagnostics: &mut Vec<Diagnostic>,
) -> Vec<Tree> {
    let mut check = Check {
        layer: Layer::Global(file.to_path_buf()),
        text,
        diagnostics,
    };
    let DeValue::Table(projects) = projects.get_ref() else {
        check.report(
            Severity::Error,
            Some(projects.span().start),
            "`projects`: expected a table of project tables; value ignored".to_owned(),
        );
        return Vec::new();
    };
    let root = sources
        .project
        .as_ref()
        .map(|project| project.root.as_path());
    let mut matching = Vec::new();
    for (key, entry) in schema::in_file_order(projects) {
        let key_text = key.get_ref().to_string();
        check.layer = Layer::GlobalProject {
            file: file.to_path_buf(),
            key: key_text.clone(),
        };
        let DeValue::Table(entry) = entry.get_ref() else {
            check.report(
                Severity::Error,
                Some(entry.span().start),
                format!("`projects.{key_text:?}`: expected a table; value ignored"),
            );
            continue;
        };
        let tree = check.table(entry, schema::ROOT, "");
        let path = expand(&key_text, sources.home.as_deref());
        if root.is_some_and(|root| files.canonical(&path) == root) {
            matching.push(tree);
        }
    }
    matching
}

fn sorted(env: &[(String, String)]) -> Vec<(&str, &str)> {
    let mut vars: Vec<_> = env
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    vars.sort_unstable();
    vars
}

/// `REXOMP_<SECTION>__<KEY>=value` as a one-value tree; other `REXOMP_*` variables are not config.
fn env_layer(var: &str, raw: &str, diagnostics: &mut Vec<Diagnostic>) -> Option<Tree> {
    let rest = var.strip_prefix(ENV_PREFIX)?;
    if !rest.contains("__") {
        return None;
    }
    let path: Vec<String> = rest.split("__").map(str::to_ascii_lowercase).collect();
    let dotted = path.join(".");
    let mut check = Check {
        layer: Layer::Env(var.to_owned()),
        text: "",
        diagnostics,
    };
    if path[0] == "subagents" {
        check.report(
            Severity::Warning,
            None,
            format!("`{dotted}`: subagents are only read from your own config files, ignored"),
        );
        return None;
    }
    let Some(kind) = schema::kind_at(&path) else {
        check.report(
            Severity::Warning,
            None,
            format!("unknown key `{dotted}`, ignored"),
        );
        return None;
    };
    let value = match kind {
        schema::Kind::Str | schema::Kind::Enum(_) => {
            Spanned::new(0..0, DeValue::String(raw.to_owned().into()))
        }
        _ => match DeValue::parse(raw) {
            Ok(value) => value,
            Err(error) => {
                check.report(
                    Severity::Error,
                    None,
                    format!(
                        "`{dotted}`: invalid value {raw:?}: {}; value ignored",
                        error.message().trim()
                    ),
                );
                return None;
            }
        },
    };
    let mut node = check.value(&value, kind, &dotted)?;
    let origin = node.origin.clone();
    let (last, parents) = path.split_last()?;
    let mut tree = Tree::from([(last.clone(), node)]);
    for segment in parents.iter().rev() {
        node = Node {
            value: Value::Table(tree),
            origin: origin.clone(),
        };
        tree = Tree::from([(segment.clone(), node)]);
    }
    Some(tree)
}

/// `git.worktree_directory` of a Zed settings file (JSON with comments), if set.
fn zed_worktree_directory(files: &dyn Files, path: &Path) -> Option<String> {
    let settings: serde_json::Value = json5::from_str(&files.read(path).ok()?).ok()?;
    settings
        .get("git")?
        .get("worktree_directory")?
        .as_str()
        .map(str::to_owned)
}

/// `~/x` against `home`; other paths unchanged.
pub(crate) fn expand(path: &str, home: Option<&Path>) -> PathBuf {
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ if path == "~" => home.map_or_else(|| PathBuf::from(path), Path::to_path_buf),
        _ => PathBuf::from(path),
    }
}
