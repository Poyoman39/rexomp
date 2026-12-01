use super::app::{Row, WorktreeRow};
use crate::{config, git};
use std::fs;
use std::path::{Path, PathBuf};

pub fn path() -> Option<PathBuf> {
    let main = git::worktrees().ok()?.into_iter().next()?.path;
    let key = main.trim_start_matches('/').replace('/', "-");
    Some(
        config::get_xdg_dir("XDG_STATE_HOME", ".local/state")
            .ok()?
            .join("preview")
            .join(format!("{key}.json")),
    )
}

pub fn read(path: &Path) -> Option<(Vec<Row>, Vec<WorktreeRow>)> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

pub fn write(path: &Path, rows: &[Row], worktree_rows: &[WorktreeRow]) {
    let Ok(text) = serde_json::to_string(&(rows, worktree_rows)) else {
        return;
    };
    let temporary = path.with_extension("json.tmp");
    let _ = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(&temporary, text))
        .and_then(|()| fs::rename(&temporary, path));
}
