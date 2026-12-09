use std::collections::HashMap;
use std::fs;
use std::hash::Hash;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Values kept per key while their tag stays and for at most `ttl`. The lock is held while a value
/// is computed, so concurrent fetches wait for one computation instead of repeating it.
pub(super) struct Memo<K, T, V> {
    ttl: Duration,
    slots: Mutex<HashMap<K, (Instant, T, V)>>,
}

impl<K: Eq + Hash, T: PartialEq, V: Clone> Memo<K, T, V> {
    pub(super) fn new(ttl: Duration) -> Memo<K, T, V> {
        Memo {
            ttl,
            slots: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn get<E>(
        &self,
        key: K,
        tag: T,
        compute: impl FnOnce() -> Result<V, E>,
    ) -> Result<V, E> {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, seen, value)) = slots.get(&key)
            && *seen == tag
            && at.elapsed() < self.ttl
        {
            return Ok(value.clone());
        }
        let value = compute()?;
        slots.insert(key, (Instant::now(), tag, value.clone()));
        Ok(value)
    }
}

/// What a scan of a growing jsonl file has seen so far.
struct Tail<S> {
    offset: u64,
    /// The scan started inside a line, which is skipped.
    mid_line: bool,
    seen: S,
}

/// Line scans of growing jsonl files: each file is read only past where its last scan stopped,
/// from scratch when it shrank.
pub(super) struct Tails<S> {
    /// How far from its end a file is first read.
    window: u64,
    files: Mutex<HashMap<PathBuf, Tail<S>>>,
}

impl<S: Clone + Default> Tails<S> {
    pub(super) fn new(window: u64) -> Tails<S> {
        Tails {
            window,
            files: Mutex::new(HashMap::new()),
        }
    }

    /// Feeds `each` the whole lines added since the last scan, and returns what it has seen.
    pub(super) fn scan(&self, path: &Path, mut each: impl FnMut(&mut S, &str)) -> Option<S> {
        let mut file = fs::File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        let start = |len: u64| Tail {
            offset: len.saturating_sub(self.window),
            mid_line: len > self.window,
            seen: S::default(),
        };
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        let tail = files.entry(path.to_owned()).or_insert_with(|| start(len));
        if len < tail.offset {
            *tail = start(len);
        }
        let mut chunk = Vec::new();
        file.seek(SeekFrom::Start(tail.offset)).ok()?;
        file.take(len - tail.offset).read_to_end(&mut chunk).ok()?;
        // Only whole lines count: a line still being written is read next time.
        let complete = chunk.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let from = if tail.mid_line {
            chunk[..complete]
                .iter()
                .position(|&b| b == b'\n')
                .map_or(0, |i| i + 1)
        } else {
            0
        };
        for line in chunk[from..complete].split(|&b| b == b'\n') {
            if let Ok(line) = std::str::from_utf8(line)
                && !line.is_empty()
            {
                each(&mut tail.seen, line);
            }
        }
        if complete > 0 {
            tail.mid_line = false;
        }
        tail.offset += complete as u64;
        Some(tail.seen.clone())
    }
}
