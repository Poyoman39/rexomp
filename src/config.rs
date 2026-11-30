use crate::{Result, run};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

#[derive(Deserialize, Serialize)]
pub struct Config {
    pub notion: Option<Notion>,
    pub worktree: Option<Worktree>,
}

#[derive(Deserialize, Serialize)]
pub struct Worktree {
    pub init: Option<Init>,
}

#[derive(Deserialize, Serialize)]
pub struct Init {
    pub zed_tasks: Option<PathBuf>,
}

#[derive(Deserialize, Serialize)]
pub struct Notion {
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub sources: Vec<Source>,
}

#[derive(Deserialize, Serialize)]
pub struct Source {
    pub database: String,
    pub filter: Value,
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
        Ok(Config {
            notion: config.notion.map(|notion| Notion {
                token: env::var("REXOMP_NOTION_TOKEN").unwrap_or(notion.token),
                ..notion
            }),
            ..config
        })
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
