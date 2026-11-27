use crate::{Result, run};
use std::env;
use std::path::PathBuf;

pub fn load() -> Result<bool> {
    [
        env::current_dir().ok(),
        run("git", &["rev-parse", "--show-toplevel"])
            .ok()
            .map(|root| PathBuf::from(root.trim())),
        env::home_dir(),
    ]
    .into_iter()
    .flatten()
    .map(|dir| dir.join(".rexomp"))
    .find(|path| path.is_file())
    .map_or(Ok(false), |path| {
        dotenvy::from_path(path).map(|()| true).map_err(Into::into)
    })
}
