use crate::{Result, git};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

const KEEP: usize = 500;

pub struct Seen {
    path: PathBuf,
    sources: BTreeMap<String, Vec<String>>,
}

fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

impl Seen {
    pub fn load() -> Result<Seen> {
        let project = git::root()?;
        let path = env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| env::home_dir().map(|home| home.join(".local").join("state")))
            .ok_or("no home directory")?
            .join("rexomp")
            .join("seen")
            .join(format!("{:016x}.json", fnv(&project.to_string_lossy())));
        let sources = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        Ok(Seen { path, sources })
    }

    pub fn knows(&self, source: &str) -> bool {
        self.sources.contains_key(source)
    }

    pub fn contains(&self, source: &str, id: &str) -> bool {
        self.sources
            .get(source)
            .is_some_and(|ids| ids.iter().any(|known| known == id))
    }

    pub fn add(&mut self, source: &str, ids: impl IntoIterator<Item = String>) -> Result<()> {
        let known = self.sources.remove(source).unwrap_or_default();
        let merged: Vec<String> = known.into_iter().chain(ids).collect();
        let kept = merged.len().saturating_sub(KEEP);
        self.sources
            .insert(source.to_owned(), merged.into_iter().skip(kept).collect());
        fs::create_dir_all(self.path.parent().ok_or("no state directory")?)?;
        fs::write(&self.path, serde_json::to_string(&self.sources)?)?;
        Ok(())
    }
}
