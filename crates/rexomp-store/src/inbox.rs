//! The inbox (§6.4): `inbox/new/<id>.json` messages, delivered exactly once across masters by
//! atomic rename: `new/X` → `claimed/<master>/X` → `done/X`, or back to `new/` on failure.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rexomp_domain::inbox::InboxMessage;

use crate::atomic::Atomic;
use crate::error::{At, Result};
use crate::paths::StateDir;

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
    /// back in `new/` for another master.
    pub fn recover(dir: &StateDir, master: &str, transcript: Option<&Path>) -> Result<Recovered> {
        let text = transcript
            .and_then(|path| fs::read_to_string(path).ok())
            .unwrap_or_default();
        let mut recovered = Recovered::default();
        for id in Self::claimed_by(dir, master)? {
            if text.contains(&marker(&id)) {
                Self::done(dir, master, &id)?;
                recovered.done += 1;
            } else {
                Self::release(dir, master, &id)?;
                recovered.requeued += 1;
            }
        }
        Ok(recovered)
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
    use std::fs;

    use rexomp_domain::inbox::{InboxMessage, MessageKind};

    use super::{Inbox, marker};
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
    }
}
