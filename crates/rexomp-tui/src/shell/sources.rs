use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rexomp_exec::{Cmd, ExecError, Runner, System};

use super::{DEFAULT_TIMEOUT, HARD_TIMEOUT, Host, cache_file};
use crate::data::SourceData;
use crate::def::CommandSource;

/// The last data of each source on disk, for the next start's first frame. Written from the
/// fetch threads, when the data changed or the copy is [`SourceCache::REFRESH`] old.
pub(super) struct SourceCache {
    dir: PathBuf,
    /// A hash of each source's last written content (all but `fetched_at`), and when.
    saved: Mutex<HashMap<String, (u64, Instant)>>,
}

impl SourceCache {
    const REFRESH: Duration = Duration::from_secs(30);

    pub(super) fn new(dir: PathBuf) -> SourceCache {
        SourceCache {
            dir,
            saved: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn save(&self, id: &str, data: &SourceData, now: Instant) {
        let Ok(content) =
            serde_json::to_string(&(&data.items, &data.meta, &data.text, &data.error))
        else {
            return;
        };
        let mut hasher = DefaultHasher::new();
        content.hash(&mut hasher);
        if !self.due(id, hasher.finish(), now) {
            return;
        }
        if let Ok(text) = serde_json::to_string(data) {
            let _ = std::fs::write(cache_file(&self.dir, id), text);
        }
    }

    /// Whether content with this hash is worth writing now; records it when it is.
    pub(super) fn due(&self, id: &str, hash: u64, now: Instant) -> bool {
        let Ok(mut saved) = self.saved.lock() else {
            return true;
        };
        let fresh = saved.get(id).is_some_and(|(last, at)| {
            *last == hash && now.saturating_duration_since(*at) < Self::REFRESH
        });
        if !fresh {
            saved.insert(id.to_owned(), (hash, now));
        }
        !fresh
    }
}

/// Coalesces a burst of watcher events into one definition load, and never runs two at once.
#[derive(Default)]
pub(super) struct Reload {
    due: Option<Instant>,
    loading: bool,
    /// An event came during the load: load once more after it.
    again: bool,
}

impl Reload {
    const QUIET: Duration = Duration::from_millis(200);

    pub(super) fn event(&mut self, now: Instant) {
        if self.loading {
            self.again = true;
        } else {
            self.due.get_or_insert(now + Self::QUIET);
        }
    }

    /// `true` when a load starts now.
    pub(super) fn start(&mut self, now: Instant) -> bool {
        if self.due.is_none_or(|due| now < due) {
            return false;
        }
        self.due = None;
        self.loading = true;
        true
    }

    pub(super) fn done(&mut self, now: Instant) {
        self.loading = false;
        if std::mem::take(&mut self.again) {
            self.due = Some(now + Self::QUIET);
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.due
    }
}

/// Runs a command source (§18.4): argv without a shell, an env allowlist, a timeout.
pub struct CommandRunner;

impl CommandRunner {
    pub fn run(source: &CommandSource, host: &dyn Host) -> Result<SourceData, String> {
        let timeout = source
            .timeout
            .as_deref()
            .and_then(rexomp_domain::duration::parse)
            .unwrap_or(DEFAULT_TIMEOUT)
            .min(HARD_TIMEOUT);
        let output = Self::output(source, host, timeout)?;
        SourceData::parse(&output, source.shape.as_deref() == Some("lines"))
    }

    pub fn output(
        source: &CommandSource,
        host: &dyn Host,
        timeout: Duration,
    ) -> Result<String, String> {
        let home = std::env::var("HOME").unwrap_or_default();
        let expand = |arg: &String| match arg.strip_prefix("~/") {
            Some(rest) => format!("{home}/{rest}"),
            None => arg.clone(),
        };
        let (program, args) = source.command.split_first().ok_or("empty command")?;
        let cmd = ["PATH", "HOME", "LANG", "USER", "TMPDIR"]
            .iter()
            .map(|key| (*key).to_owned())
            .chain(source.env.iter().cloned())
            .filter_map(|key| std::env::var(&key).ok().map(|value| (key, value)))
            .chain(host.source_env())
            .fold(
                Cmd::new(expand(program), timeout)
                    .args(args.iter().map(expand))
                    .cwd(host.cwd(source.cwd.as_deref().unwrap_or("root")))
                    .env_clear(),
                |cmd, (key, value)| cmd.env(key, value),
            );
        let output = System.run(&cmd).map_err(|error| match error {
            ExecError::Spawn { source: error, .. } => format!("{program}: {error}"),
            ExecError::Timeout { after, .. } => format!("timed out after {} s", after.as_secs()),
        })?;
        if !output.success() {
            return Err(format!("exited with {}", output.code));
        }
        Ok(output.stdout)
    }
}
