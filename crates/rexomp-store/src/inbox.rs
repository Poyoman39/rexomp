//! The inboxes (§6.4): the masters' `inbox/`, one per rexompTab at `inbox/tabs/<slug>/`, one per
//! sub at `inbox/subs/<id>/`, and one per other caller of a sub at `inbox/agents/<block>/`. Each
//! holds `new/<id>.json` messages, delivered exactly once by atomic rename: `new/X` →
//! `claimed/<block>/X` → `done/X`, or back to `new/` on failure. An extension may park a message
//! in `held/<block>/` until its next turn.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rexomp_domain::inbox::InboxMessage;
use rexomp_domain::naming::Naming;

use crate::error::{At, Result, StoreError};
use crate::paths::StateDir;
use rexomp_exec::atomic::Atomic;

/// Recovery searches this much of a transcript's end first: a ping lands near where it died.
const TRANSCRIPT_TAIL: u64 = 4 * 1024 * 1024;

/// The text an agent receives; its transcript then holds this exact marker, which recovery
/// searches for.
pub fn marker(id: &str) -> String {
    format!("REXOMP-PING {id}")
}

/// Whose inbox: the masters' one, one rexompTab's, one sub's, or one agent's by its block, for
/// what its subs answer when it is no rexompTab.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum InboxTarget {
    Masters,
    Tab(String),
    Sub(String),
    Agent(String),
}

impl InboxTarget {
    pub fn root(&self, dir: &StateDir) -> Result<PathBuf> {
        let inbox = dir.path().join("inbox");
        match self {
            InboxTarget::Masters => Ok(inbox),
            InboxTarget::Tab(slug) if Naming::slug_valid(slug) => {
                Ok(inbox.join(Inbox::TABS).join(slug))
            }
            InboxTarget::Tab(slug) => Err(StoreError::Slug(slug.clone())),
            InboxTarget::Sub(id) if Naming::slug_valid(id) => Ok(inbox.join(Inbox::SUBS).join(id)),
            InboxTarget::Agent(block) if Inbox::block_valid(block) => {
                Ok(inbox.join(Inbox::AGENTS).join(block))
            }
            InboxTarget::Sub(name) | InboxTarget::Agent(name) => {
                Err(StoreError::InboxName(name.clone()))
            }
        }
    }
}

pub struct Inbox;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Recovered {
    pub done: usize,
    pub requeued: usize,
}

impl Inbox {
    const TABS: &'static str = "tabs";
    const SUBS: &'static str = "subs";
    const AGENTS: &'static str = "agents";

    fn block_valid(block: &str) -> bool {
        !block.is_empty() && !block.starts_with('.') && !block.contains('/')
    }

    fn file(id: &str) -> String {
        format!("{id}.json")
    }

    /// `inbox/tabs/`, which holds the rexompTabs' inboxes.
    pub fn tabs_root(dir: &StateDir) -> PathBuf {
        dir.path().join("inbox").join(Self::TABS)
    }

    pub fn subs_root(dir: &StateDir) -> PathBuf {
        dir.path().join("inbox").join(Self::SUBS)
    }

    pub fn agents_root(dir: &StateDir) -> PathBuf {
        dir.path().join("inbox").join(Self::AGENTS)
    }

    /// Whether a message still has to reach its agent.
    pub fn in_flight(dir: &StateDir, target: &InboxTarget) -> Result<bool> {
        let claimed = target.root(dir)?.join("claimed");
        Ok(!Self::pending_in(dir, target)?.is_empty()
            || Self::names(&claimed)?
                .iter()
                .any(|owner| Self::ids(&claimed.join(owner)).is_ok_and(|ids| !ids.is_empty())))
    }

    /// Deletes a sub's or an agent's inbox: its reader is gone for good.
    pub fn remove(dir: &StateDir, target: &InboxTarget) -> Result<()> {
        let root = target.root(dir)?;
        match fs::remove_dir_all(&root) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other.at(&root),
        }
    }

    /// Slugs of the rexompTabs that have an inbox.
    pub fn tabs(dir: &StateDir) -> Result<Vec<String>> {
        let mut slugs = Self::names(&Self::tabs_root(dir))?;
        slugs.retain(|slug| Naming::slug_valid(slug));
        Ok(slugs)
    }

    /// Posts to the masters' inbox.
    pub fn post(dir: &StateDir, message: &InboxMessage) -> Result<bool> {
        Self::post_to(dir, &InboxTarget::Masters, message)
    }

    /// Creates a message (create-only: posting the same id again is a no-op). A message already
    /// claimed, held or done is not posted again.
    pub fn post_to(dir: &StateDir, target: &InboxTarget, message: &InboxMessage) -> Result<bool> {
        let root = target.root(dir)?;
        let name = Self::file(&message.id);
        if Self::delivered_or_taken(&root, &name) {
            return Ok(false);
        }
        let new = root.join("new");
        for folder in [&new, &dir.tmp()] {
            fs::create_dir_all(folder).at(folder)?;
        }
        let path = new.join(&name);
        let bytes = serde_json::to_vec_pretty(message).at(&path)?;
        match Atomic::create_new(&dir.tmp(), &path, &bytes) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            other => other.at(&path).map(|()| true),
        }
    }

    fn delivered_or_taken(root: &Path, name: &str) -> bool {
        root.join("done").join(name).exists()
            || ["claimed", "held"].into_iter().any(|kind| {
                fs::read_dir(root.join(kind))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|owner| owner.path().join(name).exists())
            })
    }

    /// Ids waiting in the masters' `new/`, oldest first.
    pub fn pending(dir: &StateDir) -> Result<Vec<String>> {
        Self::pending_in(dir, &InboxTarget::Masters)
    }

    /// Ids waiting in `new/`, oldest first.
    pub fn pending_in(dir: &StateDir, target: &InboxTarget) -> Result<Vec<String>> {
        Self::ids(&target.root(dir)?.join("new"))
    }

    pub fn read_pending(dir: &StateDir) -> Result<Vec<InboxMessage>> {
        let new = InboxTarget::Masters.root(dir)?.join("new");
        Ok(Self::pending(dir)?
            .iter()
            .filter_map(|id| Self::read_message(&new.join(Self::file(id))))
            .collect())
    }

    pub fn newest_in(
        dir: &StateDir,
        target: &InboxTarget,
    ) -> Result<impl Iterator<Item = InboxMessage>> {
        let root = target.root(dir)?;
        let mut folders = vec![root.join("new"), root.join("done")];
        for kind in ["claimed", "held"] {
            let parent = root.join(kind);
            folders.extend(
                Self::names(&parent)?
                    .into_iter()
                    .map(|owner| parent.join(owner)),
            );
        }
        let mut files = Vec::new();
        for folder in &folders {
            files.extend(
                Self::ids(folder)?
                    .iter()
                    .map(|id| folder.join(Self::file(id))),
            );
        }
        files.sort_unstable_by(|a, b| b.file_name().cmp(&a.file_name()));
        Ok(files
            .into_iter()
            .filter_map(|path| Self::read_message(&path)))
    }

    fn read_message(path: &Path) -> Option<InboxMessage> {
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    pub fn done_count(dir: &StateDir) -> Result<usize> {
        Ok(Self::ids(&InboxTarget::Masters.root(dir)?.join("done"))?.len())
    }

    pub fn held_count(dir: &StateDir) -> Result<usize> {
        let held = InboxTarget::Masters.root(dir)?.join("held");
        Self::names(&held)?
            .iter()
            .map(|owner| Ok(Self::ids(&held.join(owner))?.len()))
            .sum()
    }

    pub fn request_delivery(dir: &StateDir) -> Result<usize> {
        let held = InboxTarget::Masters.root(dir)?.join("held");
        let waiting: Vec<PathBuf> = Self::names(&held)?
            .into_iter()
            .map(|owner| held.join(owner))
            .filter(|folder| Self::ids(folder).is_ok_and(|ids| !ids.is_empty()))
            .collect();
        for folder in &waiting {
            let flag = folder.join(".deliver");
            fs::write(&flag, "").at(&flag)?;
        }
        Ok(waiting.len())
    }

    pub fn claimed_by(dir: &StateDir, master: &str) -> Result<Vec<String>> {
        Self::claimed_by_in(dir, &InboxTarget::Masters, master)
    }

    pub fn claimed_by_in(dir: &StateDir, target: &InboxTarget, owner: &str) -> Result<Vec<String>> {
        Self::ids(&target.root(dir)?.join("claimed").join(owner))
    }

    /// Masters with claims in flight.
    pub fn claimers(dir: &StateDir) -> Result<Vec<String>> {
        Self::names(&InboxTarget::Masters.root(dir)?.join("claimed"))
    }

    /// Blocks with claimed or held messages, each once.
    pub fn owners_in(dir: &StateDir, target: &InboxTarget) -> Result<Vec<String>> {
        let root = target.root(dir)?;
        let mut owners = Self::names(&root.join("claimed"))?;
        owners.extend(Self::names(&root.join("held"))?);
        owners.sort();
        owners.dedup();
        Ok(owners)
    }

    fn names(path: &Path) -> Result<Vec<String>> {
        let entries = match fs::read_dir(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            other => other.at(path)?,
        };
        Ok(entries
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect())
    }

    fn ids(path: &Path) -> Result<Vec<String>> {
        let mut ids: Vec<String> = Self::names(path)?
            .into_iter()
            .filter_map(|name| name.strip_suffix(".json").map(str::to_owned))
            .collect();
        ids.sort();
        Ok(ids)
    }

    /// Claims a message for `owner`. Exactly one claimant wins; the others get `None`.
    pub fn claim_in(
        dir: &StateDir,
        target: &InboxTarget,
        owner: &str,
        id: &str,
    ) -> Result<Option<InboxMessage>> {
        let root = target.root(dir)?;
        let claimed = root.join("claimed").join(owner);
        fs::create_dir_all(&claimed).at(&claimed)?;
        let to = claimed.join(Self::file(id));
        match fs::rename(root.join("new").join(Self::file(id)), &to) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other.at(&to)?,
        }
        let bytes = fs::read(&to).at(&to)?;
        Ok(Some(serde_json::from_slice(&bytes).at(&to)?))
    }

    /// The owner delivered it.
    pub fn done_in(dir: &StateDir, target: &InboxTarget, owner: &str, id: &str) -> Result<()> {
        Self::finish(&target.root(dir)?, "claimed", owner, id, "done")
    }

    /// The owner could not deliver it: someone else may.
    pub fn release_in(dir: &StateDir, target: &InboxTarget, owner: &str, id: &str) -> Result<()> {
        Self::finish(&target.root(dir)?, "claimed", owner, id, "new")
    }

    pub fn hold_in(dir: &StateDir, target: &InboxTarget, owner: &str, id: &str) -> Result<()> {
        let root = target.root(dir)?;
        let name = Self::file(id);
        let held = root.join("held").join(owner);
        fs::create_dir_all(&held).at(&held)?;
        let dest = held.join(&name);
        match fs::rename(root.join("claimed").join(owner).join(&name), &dest) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other.at(&dest),
        }
    }

    /// `held/<owner>/`, where the dashboard asks for delivery with a `.deliver` file.
    pub fn held_dir(dir: &StateDir, target: &InboxTarget, owner: &str) -> Result<PathBuf> {
        Ok(target.root(dir)?.join("held").join(owner))
    }

    /// The messages parked in `held/<owner>/`, oldest first.
    pub fn held_in(dir: &StateDir, target: &InboxTarget, owner: &str) -> Result<Vec<InboxMessage>> {
        let held = Self::held_dir(dir, target, owner)?;
        Ok(Self::ids(&held)?
            .iter()
            .filter_map(|id| Self::read_message(&held.join(Self::file(id))))
            .collect())
    }

    pub fn release_held_in(dir: &StateDir, target: &InboxTarget, owner: &str) -> Result<usize> {
        let root = target.root(dir)?;
        Self::ids(&root.join("held").join(owner))?
            .iter()
            .map(|id| Self::finish(&root, "held", owner, id, "done").map(|()| 1))
            .sum()
    }

    pub fn has_held(dir: &StateDir, target: &InboxTarget, owner: &str) -> bool {
        Self::held_dir(dir, target, owner)
            .and_then(|held| Self::ids(&held))
            .is_ok_and(|ids| !ids.is_empty())
    }

    pub fn is_delivery_requested(dir: &StateDir, target: &InboxTarget, owner: &str) -> bool {
        Self::held_dir(dir, target, owner).is_ok_and(|held| held.join(".deliver").exists())
    }

    pub fn take_delivery_request(
        dir: &StateDir,
        target: &InboxTarget,
        owner: &str,
    ) -> Result<bool> {
        let flag = Self::held_dir(dir, target, owner)?.join(".deliver");
        match fs::remove_file(&flag) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error).at(&flag),
        }
    }

    /// Moves `<from>/<owner>/<id>` to `<to>/<id>`.
    fn finish(root: &Path, from: &str, owner: &str, id: &str, to: &str) -> Result<()> {
        let name = Self::file(id);
        let dest = root.join(to);
        fs::create_dir_all(&dest).at(&dest)?;
        let dest = dest.join(&name);
        match fs::rename(root.join(from).join(owner).join(&name), &dest) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other.at(&dest),
        }
    }

    pub fn recover(dir: &StateDir, master: &str, transcript: Option<&Path>) -> Result<Recovered> {
        Self::recover_in(dir, &InboxTarget::Masters, master, transcript)
    }

    /// A dead owner's claimed and held messages (§6.4 step 5): delivered if its transcript holds
    /// the marker, else back in `new/` for another delivery. Its claim and held dirs are then
    /// removed.
    pub fn recover_in(
        dir: &StateDir,
        target: &InboxTarget,
        owner: &str,
        transcript: Option<&Path>,
    ) -> Result<Recovered> {
        let root = target.root(dir)?;
        let mut taken = Vec::new();
        for kind in ["claimed", "held"] {
            for id in Self::ids(&root.join(kind).join(owner))? {
                taken.push((kind, id));
            }
        }
        let mut recovered = Recovered::default();
        if !taken.is_empty() {
            let markers: Vec<String> = taken.iter().map(|(_, id)| marker(id)).collect();
            let found = transcript.map_or_else(
                || vec![false; taken.len()],
                |path| Self::search(path, &markers, TRANSCRIPT_TAIL),
            );
            for ((kind, id), found) in taken.iter().zip(found) {
                if found {
                    Self::finish(&root, kind, owner, id, "done")?;
                    recovered.done += 1;
                } else {
                    Self::finish(&root, kind, owner, id, "new")?;
                    recovered.requeued += 1;
                }
            }
        }
        // Fails harmlessly when a claim arrived meanwhile: the next sweep recovers it.
        for kind in ["claimed", "held"] {
            let _ = fs::remove_dir(root.join(kind).join(owner));
        }
        Ok(recovered)
    }

    /// The live owner's claims its transcript holds are delivered; the others stay claimed. Reads
    /// only the transcript's end, and nothing without a claim.
    pub fn settle_in(
        dir: &StateDir,
        target: &InboxTarget,
        owner: &str,
        transcript: &Path,
    ) -> Result<usize> {
        let ids = Self::claimed_by_in(dir, target, owner)?;
        if ids.is_empty() {
            return Ok(0);
        }
        let Some(text) = Self::read_end(transcript, TRANSCRIPT_TAIL) else {
            return Ok(0);
        };
        let mut settled = 0;
        for id in ids.iter().filter(|id| text.contains(&marker(id))) {
            Self::done_in(dir, target, owner, id)?;
            settled += 1;
        }
        Ok(settled)
    }

    fn read_end(path: &Path, tail: u64) -> Option<String> {
        let mut file = File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        file.seek(SeekFrom::Start(len.saturating_sub(tail))).ok()?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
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

    /// Deletes delivered messages last modified before `cutoff`, in every inbox; returns how many.
    pub fn prune_done(dir: &StateDir, cutoff: SystemTime) -> Result<usize> {
        let mut roots = vec![InboxTarget::Masters.root(dir)?];
        for slug in Self::tabs(dir)? {
            roots.push(InboxTarget::Tab(slug).root(dir)?);
        }
        let mut pruned = 0;
        for root in roots {
            let done = root.join("done");
            let entries = match fs::read_dir(&done) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                other => other.at(&done)?,
            };
            for entry in entries.flatten() {
                if Self::older(&entry.path(), cutoff) && fs::remove_file(entry.path()).is_ok() {
                    pruned += 1;
                }
            }
        }
        Ok(pruned)
    }

    /// Removes the inboxes of rexompTabs `known` does not have any more, once nothing in them
    /// changed since `cutoff`; returns how many.
    pub fn prune_tabs(
        dir: &StateDir,
        cutoff: SystemTime,
        known: impl Fn(&str) -> bool,
    ) -> Result<usize> {
        let mut pruned = 0;
        for slug in Self::tabs(dir)? {
            if known(&slug) {
                continue;
            }
            let root = InboxTarget::Tab(slug).root(dir)?;
            let quiet = Self::older(&root, cutoff)
                && ["new", "claimed", "held", "done"]
                    .into_iter()
                    .all(|kind| Self::older(&root.join(kind), cutoff));
            if quiet && fs::remove_dir_all(&root).is_ok() {
                pruned += 1;
            }
        }
        Ok(pruned)
    }

    /// Last modified before `cutoff`; a missing path counts as old.
    fn older(path: &Path, cutoff: SystemTime) -> bool {
        match fs::metadata(path).and_then(|meta| meta.modified()) {
            Ok(modified) => modified < cutoff,
            Err(error) => error.kind() == io::ErrorKind::NotFound,
        }
    }

    pub fn deliver(
        dir: &StateDir,
        master: &str,
        send: impl FnMut(&InboxMessage) -> std::result::Result<(), String>,
    ) -> Result<usize> {
        Self::deliver_in(dir, &InboxTarget::Masters, master, send)
    }

    /// Delivers every pending message with `send`, as an extension does: claim, send, then done,
    /// or release on a send error. Returns how many were delivered.
    pub fn deliver_in(
        dir: &StateDir,
        target: &InboxTarget,
        owner: &str,
        mut send: impl FnMut(&InboxMessage) -> std::result::Result<(), String>,
    ) -> Result<usize> {
        let mut delivered = 0;
        for id in Self::pending_in(dir, target)? {
            let Some(message) = Self::claim_in(dir, target, owner, &id)? else {
                continue;
            };
            match send(&message) {
                Ok(()) => {
                    Self::done_in(dir, target, owner, &id)?;
                    delivered += 1;
                }
                Err(_) => Self::release_in(dir, target, owner, &id)?,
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

    use super::{Inbox, InboxTarget, Recovered, marker};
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
    fn the_first_message_of_a_state_dir_makes_the_folders_it_needs() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        assert!(Inbox::post(&dir, &message("01")).unwrap());
        assert_eq!(Inbox::pending(&dir).unwrap(), ["01"]);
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
            Inbox::claim_in(&dir, &InboxTarget::Masters, "dead", id)
                .unwrap()
                .unwrap();
        }
        assert!(
            Inbox::claim_in(&dir, &InboxTarget::Masters, "other", "a")
                .unwrap()
                .is_none()
        );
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
    fn a_live_owners_claims_settle_only_once_its_transcript_has_them() {
        let (tmp, dir) = dir();
        let target = InboxTarget::Masters;
        for id in ["a", "b", "c"] {
            Inbox::post(&dir, &message(id)).unwrap();
            Inbox::claim_in(&dir, &target, "m", id).unwrap().unwrap();
        }
        Inbox::hold_in(&dir, &target, "m", "c").unwrap();
        let held = Inbox::held_in(&dir, &target, "m").unwrap();
        assert_eq!(held, [message("c")]);
        let transcript = tmp.path().join("t.jsonl");
        assert_eq!(
            Inbox::settle_in(&dir, &target, "m", &transcript).unwrap(),
            0
        );
        fs::write(&transcript, marker("a")).unwrap();
        assert_eq!(
            Inbox::settle_in(&dir, &target, "m", &transcript).unwrap(),
            1
        );
        assert_eq!(Inbox::claimed_by(&dir, "m").unwrap(), ["b"]);
        assert!(Inbox::pending(&dir).unwrap().is_empty());
        assert_eq!(Inbox::done_count(&dir).unwrap(), 1);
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

    #[test]
    fn a_tab_inbox_is_apart_from_the_masters_and_recovers_held_messages() {
        let (tmp, dir) = dir();
        let tab = InboxTarget::Tab("p".to_owned());
        assert!(Inbox::post_to(&dir, &tab, &message("r1")).unwrap());
        assert!(Inbox::post_to(&dir, &tab, &message("r2")).unwrap());
        assert!(Inbox::pending(&dir).unwrap().is_empty());
        assert_eq!(Inbox::pending_in(&dir, &tab).unwrap(), ["r1", "r2"]);
        assert_eq!(Inbox::tabs(&dir).unwrap(), ["p"]);
        assert!(Inbox::post_to(&dir, &InboxTarget::Tab("../x".to_owned()), &message("x")).is_err());

        // The old block held r1 and claimed r2, then the tab was respawned elsewhere.
        Inbox::claim_in(&dir, &tab, "old", "r1").unwrap().unwrap();
        let root = tab.root(&dir).unwrap();
        fs::create_dir_all(root.join("held/old")).unwrap();
        fs::rename(
            root.join("claimed/old/r1.json"),
            root.join("held/old/r1.json"),
        )
        .unwrap();
        Inbox::claim_in(&dir, &tab, "old", "r2").unwrap().unwrap();
        assert!(!Inbox::post_to(&dir, &tab, &message("r1")).unwrap());
        assert_eq!(Inbox::owners_in(&dir, &tab).unwrap(), ["old"]);
        let transcript = tmp.path().join("t.jsonl");
        fs::write(&transcript, marker("r1")).unwrap();
        let recovered = Inbox::recover_in(&dir, &tab, "old", Some(&transcript)).unwrap();
        assert_eq!((recovered.done, recovered.requeued), (1, 1));
        assert_eq!(Inbox::pending_in(&dir, &tab).unwrap(), ["r2"]);
        assert!(Inbox::owners_in(&dir, &tab).unwrap().is_empty());
        assert_eq!(Inbox::deliver_in(&dir, &tab, "new", |_| Ok(())).unwrap(), 1);
    }

    #[test]
    fn only_quiet_inboxes_of_unknown_tabs_are_pruned() {
        let (_tmp, dir) = dir();
        for slug in ["kept", "gone"] {
            Inbox::post_to(&dir, &InboxTarget::Tab(slug.to_owned()), &message("m")).unwrap();
        }
        let known = |slug: &str| slug == "kept";
        let epoch = SystemTime::UNIX_EPOCH;
        assert_eq!(Inbox::prune_tabs(&dir, epoch, known).unwrap(), 0);
        let later = SystemTime::now() + Duration::from_secs(3_600);
        assert_eq!(Inbox::prune_tabs(&dir, later, known).unwrap(), 1);
        assert_eq!(Inbox::tabs(&dir).unwrap(), ["kept"]);
    }
}
