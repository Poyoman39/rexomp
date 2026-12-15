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

pub(super) struct Backoff<K, T, V, E> {
    ttl: Duration,
    first: Duration,
    max: Duration,
    slots: Mutex<HashMap<K, Slot<T, V, E>>>,
}

struct Slot<T, V, E> {
    value: Option<(Instant, T, V)>,
    failure: Option<Failure<E>>,
}

struct Failure<E> {
    until: Instant,
    delay: Duration,
    error: E,
}

impl<K: Eq + Hash, T: PartialEq, V: Clone, E: Clone> Backoff<K, T, V, E> {
    pub(super) fn new(ttl: Duration, first: Duration, max: Duration) -> Backoff<K, T, V, E> {
        Backoff {
            ttl,
            first,
            max,
            slots: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn get(
        &self,
        key: K,
        tag: T,
        compute: impl FnOnce() -> Result<V, E>,
    ) -> Result<V, E> {
        self.get_at(Instant::now(), key, tag, compute)
    }

    fn get_at(
        &self,
        now: Instant,
        key: K,
        tag: T,
        compute: impl FnOnce() -> Result<V, E>,
    ) -> Result<V, E> {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = slots.entry(key).or_insert(Slot {
            value: None,
            failure: None,
        });
        if let Some(failure) = &slot.failure
            && now < failure.until
        {
            return Err(failure.error.clone());
        }
        if let Some((at, seen, value)) = &slot.value
            && *seen == tag
            && now.duration_since(*at) < self.ttl
        {
            return Ok(value.clone());
        }
        match compute() {
            Ok(value) => {
                slot.value = Some((now, tag, value.clone()));
                slot.failure = None;
                Ok(value)
            }
            Err(error) => {
                let delay = slot
                    .failure
                    .as_ref()
                    .map_or(self.first, |failure| (failure.delay * 2).min(self.max));
                slot.failure = Some(Failure {
                    until: now + delay,
                    delay,
                    error: error.clone(),
                });
                Err(error)
            }
        }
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    use super::Backoff;

    fn cache() -> Backoff<(), (), u32, String> {
        Backoff::new(
            Duration::from_secs(60),
            Duration::from_secs(60),
            Duration::from_secs(300),
        )
    }

    fn computes(cache: &Backoff<(), (), u32, String>, at: Instant, ok: bool) -> bool {
        let ran = Cell::new(false);
        let _ = cache.get_at(at, (), (), || {
            ran.set(true);
            if ok { Ok(1) } else { Err("killed".to_owned()) }
        });
        ran.get()
    }

    #[test]
    fn a_failure_is_returned_again_until_its_delay() {
        let cache = cache();
        let start = Instant::now();
        assert!(computes(&cache, start, false));
        assert_eq!(
            cache.get_at(start + Duration::from_secs(59), (), (), || Ok(2)),
            Err("killed".to_owned())
        );
        assert_eq!(
            cache.get_at(start + Duration::from_secs(60), (), (), || Ok(2)),
            Ok(2)
        );
    }

    #[test]
    fn the_delay_doubles_up_to_the_cap_and_a_success_resets_it() {
        let cache = cache();
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        assert!(computes(&cache, at(0), false));
        [(60, 180), (180, 420), (420, 720)]
            .into_iter()
            .for_each(|(retry, next)| {
                assert!(computes(&cache, at(retry), false));
                assert!(!computes(&cache, at(next - 1), false));
            });
        assert!(computes(&cache, at(720), true));
        assert!(!computes(&cache, at(779), false));
        assert!(computes(&cache, at(780), false));
        assert!(!computes(&cache, at(839), false));
        assert!(computes(&cache, at(840), false));
    }
}
