use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;

use serde_json::Value;

/// The first line of a rollout: what Codex says of the session.
pub(in crate::cli) struct Rollout(Value);

impl Rollout {
    pub(in crate::cli) fn read(path: &Path) -> Option<Rollout> {
        let mut line = String::new();
        BufReader::new(File::open(path).ok()?)
            .read_line(&mut line)
            .ok()?;
        let mut meta: Value = serde_json::from_str(&line).ok()?;
        Some(Rollout(meta["payload"].take()))
    }

    /// Whether it is a conversation of its own: not a subagent's, a review's nor a side chat's. A
    /// session the app-server created has no `thread_source`.
    pub(in crate::cli) fn is_main(&self) -> bool {
        self.0["source"].is_string()
            && self.0["attached_thread"] != true
            && matches!(self.0["thread_source"].as_str(), None | Some("user"))
    }

    pub(in crate::cli) fn id(&self) -> Option<&str> {
        self.0["id"].as_str()
    }

    /// The task name the parent gave a subagent (`/root/<name>`), else the nickname Codex picked.
    pub(in crate::cli) fn subagent_name(&self) -> Option<&str> {
        self.0["agent_path"]
            .as_str()
            .and_then(|path| path.rsplit('/').next())
            .or_else(|| self.0["agent_nickname"].as_str())
            .filter(|name| !name.is_empty())
    }
}
