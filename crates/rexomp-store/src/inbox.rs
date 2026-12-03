//! The inbox (§6.4): `inbox/new/<id>.json` messages, delivered exactly once across masters by
//! atomic rename: `new/X` → `claimed/<master>/X` → `done/X`, or back to `new/` on failure.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rexomp_domain::inbox::InboxMessage;

use crate::atomic::Atomic;
use crate::error::{At, Result};
use crate::paths::StateDir;

/// Recovery searches this much of a transcript's end first: a ping lands near where it died.
const TRANSCRIPT_TAIL: u64 = 4 * 1024 * 1024;

/// The text a master's agent receives; its transcript then holds this exact marker, which
/// recovery searches for.
pub fn marker(id: &str) -> String {
    format!("REXOMP-PING {id}")
}

pub struct Inbox;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Recovered {
    pub done: usize,
    pub requeued: usize,
}

impl Inbox {
    fn root(dir: &StateDir) -> PathBuf {
        dir.path().join("inbox")
    }

    fn claimed(dir: &StateDir, master: &str) -> PathBuf {
        Self::root(dir).join("claimed").join(master)
    }

    fn file(id: &str) -> String {
        format!("{id}.json")
    }

    /// Creates a message (create-only: posting the same id again is a no-op). A message already
    /// claimed or done is not posted again.
    pub fn post(dir: &StateDir, message: &InboxMessage) -> Result<bool> {
        let name = Self::file(&message.id);
        if Self::delivered_or_claimed(dir, &name) {
            return Ok(false);
        }
        let new = dir.inbox_new();
        fs::create_dir_all(&new).at(&new)?;
        let path = new.join(&name);
        let bytes = serde_json::to_vec_pretty(message).at(&path)?;
        match Atomic::create_new(&dir.tmp(), &path, &bytes) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            other => other.at(&path).map(|()| true),
        }
    }

    fn delivered_or_claimed(dir: &StateDir, name: &str) -> bool {
        let root = Self::root(dir);
        root.join("done").join(name).exists()
            || fs::read_dir(root.join("claimed"))
                .into_iter()
                .flatten()
                .flatten()
                .any(|master| master.path().join(name).exists())
    }

    /// Ids waiting in `new/`, oldest first.
    pub fn pending(dir: &StateDir) -> Result<Vec<String>> {
        Self::ids(&dir.inbox_new())
    }

    pub fn claimed_by(dir: &StateDir, master: &str) -> Result<Vec<String>> {
        Self::ids(&Self::claimed(dir, master))
    }

    /// Masters with claims in flight.
    pub fn claimers(dir: &StateDir) -> Result<Vec<String>> {
        let path = Self::root(dir).join("claimed");
        let entries = match fs::read_dir(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            other => other.at(&path)?,
        };
        Ok(entries
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect())
    }

    fn ids(path: &Path) -> Result<Vec<String>> {
        let entries = match fs::read_dir(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            other => other.at(path)?,
        };
        let mut ids: Vec<String> = entries
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter_map(|name| name.strip_suffix(".json").map(str::to_owned))
            .collect();
        ids.sort();
        Ok(ids)
    }

    /// Claims a message for `master`. Exactly one claimant wins; the others get `None`.
    pub fn claim(dir: &StateDir, master: &str, id: &str) -> Result<Option<InboxMessage>> {
        let claimed = Self::claimed(dir, master);
        fs::create_dir_all(&claimed).at(&claimed)?;
        let to = claimed.join(Self::file(id));
        match fs::rename(dir.inbox_new().join(Self::file(id)), &to) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other.at(&to)?,
        }
        let bytes = fs::read(&to).at(&to)?;
        Ok(Some(serde_json::from_slice(&bytes).at(&to)?))
    }

    /// The master delivered it.
    pub fn done(dir: &StateDir, master: &str, id: &str) -> Result<()> {
        let done = Self::root(dir).join("done");
        fs::create_dir_all(&done).at(&done)?;
        Self::moved(
            &Self::claimed(dir, master).join(Self::file(id)),
            &done.join(Self::file(id)),
        )
    }

    /// The master could not deliver it: someone else may.
    pub fn release(dir: &StateDir, master: &str, id: &str) -> Result<()> {
        let new = dir.inbox_new();
        Self::moved(
            &Self::claimed(dir, master).join(Self::file(id)),
            &new.join(Self::file(id)),
        )
    }

    fn moved(from: &Path, to: &Path) -> Result<()> {
        match fs::rename(from, to) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other.at(to),
        }
    }

    /// A dead master's claims (§6.4 step 5): delivered if its transcript holds the marker, else
    /// back in `new/` for another master. Its claim dir is then removed.
    pub fn recover(dir: &StateDir, master: &str, transcript: Option<&Path>) -> Result<Recovered> {
        let ids = Self::claimed_by(dir, master)?;
        let mut recovered = Recovered::default();
        if !ids.is_empty() {
            let markers: Vec<String> = ids.iter().map(|id| marker(id)).collect();
            let found = transcript.map_or_else(
                || vec![false; ids.len()],
                |path| Self::search(path, &markers, TRANSCRIPT_TAIL),
            );
            for (id, found) in ids.iter().zip(found) {
                if found {
                    Self::done(dir, master, id)?;
                    recovered.done += 1;
                } else {
                    Self::release(dir, master, id)?;
                    recovered.requeued += 1;
                }
            }
        }
        // Fails harmlessly when a claim arrived meanwhile: the next sweep recovers it.
        let _ = fs::remove_dir(Self::claimed(dir, master));
        Ok(recovered)
    }

    /// Which `markers` the transcript holds: its last `tail` bytes first, the whole file only when
    /// one is missing there.
    fn search(transcript: &Path, markers: &[String], tail: u64) -> Vec<bool> {
        let mut found = vec![false; markers.len()];
        let Ok(mut file) = File::open(transcript) else {
            return found;
        };
        let len = file.metadata().map_or(0, |meta| meta.len());
        let start = len.saturating_sub(tail);
        let starts: &[u64] = if start == 0 { &[0] } else { &[start, 0] };
        for &start in starts {
            let mut bytes = Vec::new();
            if file
                .seek(SeekFrom::Start(start))
                .and_then(|_| file.read_to_end(&mut bytes))
                .is_err()
            {
                break;
            }
            let text = String::from_utf8_lossy(&bytes);
            for (found, marker) in found.iter_mut().zip(markers) {
                *found |= text.contains(marker.as_str());
            }
            if found.iter().all(|found| *found) {
                break;
            }
        }
        found
    }

    /// Deletes delivered messages last modified before `cutoff`; returns how many.
    pub fn prune_done(dir: &StateDir, cutoff: SystemTime) -> Result<usize> {
        let done = Self::root(dir).join("done");
        let entries = match fs::read_dir(&done) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            other => other.at(&done)?,
        };
        let mut pruned = 0;
        for entry in entries.flatten() {
            let old = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|modified| modified < cutoff);
            if old && fs::remove_file(entry.path()).is_ok() {
                pruned += 1;
            }
        }
        Ok(pruned)
    }

    /// Delivers every pending message with `send`, as a master's extension does: claim, send,
    /// then done, or release on a send error. Returns how many were delivered.
    pub fn deliver(
        dir: &StateDir,
        master: &str,
        mut send: impl FnMut(&InboxMessage) -> std::result::Result<(), String>,
    ) -> Result<usize> {
        let mut delivered = 0;
        for id in Self::pending(dir)? {
            let Some(message) = Self::claim(dir, master, &id)? else {
                continue;
            };
            match send(&message) {
                Ok(()) => {
                    Self::done(dir, master, &id)?;
                    delivered += 1;
                }
                Err(_) => Self::release(dir, master, &id)?,
            }
        }
        Ok(delivered)
    }
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File};
    use std::time::{Duration, SystemTime};

    use rexomp_domain::inbox::{InboxMessage, MessageKind};

    use super::{Inbox, Recovered, marker};
    use crate::paths::StateDir;

    fn message(id: &str) -> InboxMessage {
        InboxMessage {
            id: id.to_owned(),
            kind: MessageKind::Wrap,
            from: "w".to_owned(),
            text: "w wrapped".to_owned(),
            reference: None,
        }
    }

    fn dir() -> (tempfile::TempDir, StateDir) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        (tmp, dir)
    }

    #[test]
    fn two_masters_deliver_each_message_exactly_once() {
        let (_tmp, dir) = dir();
        for id in ["01", "02", "03", "04"] {
            assert!(Inbox::post(&dir, &message(id)).unwrap());
        }
        assert!(!Inbox::post(&dir, &message("01")).unwrap());
        let mut seen = Vec::new();
        // m2 fails once on 02: it goes back to new/ and m1 delivers it.
        let mut failed = false;
        Inbox::deliver(&dir, "m2", |m| {
            if m.id == "02" && !failed {
                failed = true;
                return Err("busy".to_owned());
            }
            seen.push(("m2", m.id.clone()));
            Ok(())
        })
        .unwrap();
        Inbox::deliver(&dir, "m1", |m| {
            seen.push(("m1", m.id.clone()));
            Ok(())
        })
        .unwrap();
        let mut ids: Vec<&str> = seen.iter().map(|(_, id)| id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["01", "02", "03", "04"]);
        assert_eq!(seen.iter().find(|(_, id)| id == "02").unwrap().0, "m1");
        // Delivered messages are never posted again.
        assert!(!Inbox::post(&dir, &message("03")).unwrap());
        assert!(Inbox::pending(&dir).unwrap().is_empty());
    }

    #[test]
    fn a_dead_masters_claims_are_delivered_or_requeued_from_its_transcript() {
        let (tmp, dir) = dir();
        for id in ["a", "b"] {
            Inbox::post(&dir, &message(id)).unwrap();
            Inbox::claim(&dir, "dead", id).unwrap().unwrap();
        }
        assert!(Inbox::claim(&dir, "other", "a").unwrap().is_none());
        let transcript = tmp.path().join("t.jsonl");
        fs::write(
            &transcript,
            format!("{{\"text\":\"{} w wrapped\"}}\n", marker("a")),
        )
        .unwrap();
        let recovered = Inbox::recover(&dir, "dead", Some(&transcript)).unwrap();
        assert_eq!((recovered.done, recovered.requeued), (1, 1));
        assert_eq!(Inbox::pending(&dir).unwrap(), ["b"]);
        assert!(Inbox::claimed_by(&dir, "dead").unwrap().is_empty());
        assert_eq!(Inbox::claimers(&dir).unwrap(), ["other"]);

        // Nothing claimed: no transcript read, and the empty dir goes.
        let recovered = Inbox::recover(&dir, "other", Some(&tmp.path().join("missing"))).unwrap();
        assert_eq!(recovered, Recovered::default());
        assert!(Inbox::claimers(&dir).unwrap().is_empty());
    }

    #[test]
    fn the_transcript_search_falls_back_to_the_whole_file_for_markers_not_in_its_tail() {
        let tmp = tempfile::tempdir().unwrap();
        let transcript = tmp.path().join("t.jsonl");
        let head = marker("head");
        let tail = marker("tail");
        fs::write(&transcript, format!("{head}\n{}\n{tail}\n", "x".repeat(64))).unwrap();
        let markers = [head, tail, marker("absent")];
        assert_eq!(
            Inbox::search(&transcript, &markers, 32),
            [true, true, false]
        );
        assert_eq!(Inbox::search(&transcript, &markers[..2], 32), [true, true]);
    }

    #[test]
    fn pruning_deletes_only_delivered_messages_older_than_the_cutoff() {
        let (_tmp, dir) = dir();
        for id in ["old", "new"] {
            Inbox::post(&dir, &message(id)).unwrap();
        }
        Inbox::deliver(&dir, "m", |_| Ok(())).unwrap();
        let epoch = SystemTime::UNIX_EPOCH;
        let done = dir.path().join("inbox/done");
        File::options()
            .write(true)
            .open(done.join("old.json"))
            .unwrap()
            .set_modified(epoch + Duration::from_secs(1_000))
            .unwrap();
        Inbox::post(&dir, &message("pending")).unwrap();

        let pruned = Inbox::prune_done(&dir, epoch + Duration::from_secs(2_000)).unwrap();
        assert_eq!(pruned, 1);
        assert!(!done.join("old.json").exists());
        assert!(done.join("new.json").exists());
        assert_eq!(Inbox::pending(&dir).unwrap(), ["pending"]);
    }
}
