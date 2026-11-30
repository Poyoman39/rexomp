use crate::Result;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://api.github.com/repos/Poyoman39/rexomp/releases";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
}

fn state() -> Option<PathBuf> {
    Some(
        env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| env::home_dir().map(|home| home.join(".local").join("state")))?
            .join("rexomp")
            .join("last-version"),
    )
}

fn version(text: &str) -> Option<(u64, u64, u64)> {
    let numbers: Vec<u64> = text
        .trim()
        .trim_start_matches('v')
        .split('.')
        .map(|part| part.parse().ok())
        .collect::<Option<_>>()?;
    match numbers.as_slice() {
        [major, minor, patch] => Some((*major, *minor, *patch)),
        _ => None,
    }
}

pub fn seen() -> Result<()> {
    let path = state().ok_or("no home directory")?;
    fs::create_dir_all(path.parent().ok_or("no state directory")?)?;
    fs::write(path, CURRENT)?;
    Ok(())
}

fn section(body: &str) -> Option<String> {
    let start = body.find("## What's new")?;
    let rest = &body[start..];
    let end = rest[2..].find("\n## ").map_or(rest.len(), |end| end + 2);
    Some(rest[..end].trim().to_owned())
}

fn notes(old: (u64, u64, u64), new: (u64, u64, u64)) -> Result<String> {
    let releases: Vec<Release> = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?
        .get(RELEASES)
        .header("User-Agent", "rexomp")
        .header("Accept", "application/vnd.github+json")
        .send()?
        .error_for_status()?
        .json()?;
    Ok(releases
        .into_iter()
        .filter_map(|release| {
            let version = version(&release.tag_name)?;
            (version > old && version <= new)
                .then(|| Some((version, section(release.body.as_deref()?)?)))?
        })
        .collect::<BTreeMap<_, _>>()
        .into_values()
        .rev()
        .collect::<Vec<_>>()
        .join("\n\n"))
}

pub fn between(old: &str, new: &str) -> Option<String> {
    notes(version(old)?, version(new)?)
        .ok()
        .filter(|notes| !notes.is_empty())
}

pub fn check() -> Option<String> {
    let stored = fs::read_to_string(state()?).ok();
    let Some(stored) = stored else {
        let _ = seen();
        return None;
    };
    let old = version(&stored)?;
    let new = version(CURRENT)?;
    (new > old).then(|| {
        notes(old, new).map_or_else(
            |_| {
                format!("Rexomp updated to {CURRENT}\nhttps://github.com/Poyoman39/rexomp/releases")
            },
            |notes| format!("Rexomp updated {} → {CURRENT}\n\n{notes}", stored.trim()),
        )
    })
}
