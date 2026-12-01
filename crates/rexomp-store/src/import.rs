//! `rexomp import eclips` (§6.6, §12.6): an eclips project state dir becomes intents and inbox
//! messages. The eclips dir is only read. Every intent's id is derived from its source and target,
//! so a second run, or two launches racing, never queue the same thing twice.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rexomp_domain::calendar::Utc;
use rexomp_domain::clock::Clock;
use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::memory::MemoryKit;
use rexomp_domain::ops::{ClientInfo, Intent, Op};
use rexomp_domain::state::{Master, State, Worker, WorkerStatus};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::atomic::Atomic;
use crate::clock::Millis;
use crate::error::{At, Result};
use crate::intents::Intents;
use crate::overlay::Overlay;
use crate::paths::StateDir;

const MEMORY_TARGET: &str = "knowledge/eclips-memory.md";

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Outcome {
    Queued,
    /// `--dry-run`: would be queued.
    Planned,
    /// Already in the state or pending: nothing to do.
    Present,
    Skipped(String),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Item {
    pub source: String,
    pub target: String,
    pub outcome: Outcome,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ImportReport {
    pub items: Vec<Item>,
    /// The inbox message asking a master to split `eclips-memory.md`, when it was posted now.
    pub proposal: Option<String>,
}

/// `workers.json` entry of eclips; fields vary across eclips versions.
#[derive(Deserialize)]
struct EclipsWorker {
    slug: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    title: Option<String>,
    branch: Option<String>,
    base: Option<String>,
    worktree: Option<String>,
    rex_session: Option<String>,
    block: Option<String>,
    window: Option<String>,
    status: Option<String>,
    result: Option<String>,
    created_at: Option<String>,
    wrapped_at: Option<String>,
}

/// `master.json` of eclips: one master, usually dead by now; kept so its omp session can resume.
#[derive(Deserialize)]
struct EclipsMaster {
    rex_session: Option<String>,
    block: Option<String>,
    omp_session_file: Option<String>,
}

/// `imports/eclips.json`: written once a non-dry import ran, so the launch hook runs it once.
#[derive(Serialize, Deserialize)]
struct Marker {
    source: String,
    at: u64,
}

struct Planned {
    item: Item,
    intent: Option<Intent>,
}

pub struct EclipsImport;

impl EclipsImport {
    /// Model roles eclips used and their rexomp names. Printed for the user; omp config is never edited.
    pub const ROLES: &'static [(&'static str, &'static str)] = &[
        ("@eclips", "@rexomp"),
        ("@eclips-worker", "@rexomp-worker"),
        ("@ask", "@rexomp-ask"),
    ];

    /// `$XDG_STATE_HOME/eclips/<project>/`, else `~/.local/state/eclips/<project>/`.
    pub fn source(
        project: &str,
        xdg_state_home: Option<PathBuf>,
        home: Option<PathBuf>,
    ) -> Option<PathBuf> {
        let base = xdg_state_home
            .filter(|path| path.is_absolute())
            .or_else(|| home.map(|home| home.join(".local").join("state")))?;
        Some(base.join("eclips").join(project))
    }

    /// Imports `source` into `dir`, or only plans it with `dry_run`.
    pub fn run(
        dir: &StateDir,
        source: &Path,
        kit: &dyn MemoryKit,
        clock: &dyn Clock,
        client: &ClientInfo,
        dry_run: bool,
    ) -> Result<ImportReport> {
        if !source.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "no eclips state dir",
            ))
            .at(source);
        }
        let state = Overlay::read(dir, kit)?.state;
        let now = clock.millis();
        let mut planned = Vec::new();
        for (from, to) in [("sessions", "summaries"), ("briefs", "briefs")] {
            for (name, content, mtime) in Self::markdown(&source.join(from))? {
                let item = (format!("{from}/{name}"), format!("{to}/{name}"));
                planned.push(Self::memory_file(&state, item, content, mtime, now, client));
            }
        }
        let memory_md = source.join("memory.md");
        if let Some((content, mtime)) = Self::read(&memory_md)? {
            let item = ("memory.md".to_owned(), MEMORY_TARGET.to_owned());
            planned.push(Self::memory_file(&state, item, content, mtime, now, client));
        }
        let master_json = source.join("master.json");
        if let Some((text, mtime)) = Self::read(&master_json)? {
            let master: EclipsMaster = serde_json::from_str(&text).at(&master_json)?;
            planned.push(Self::master(&state, master, mtime, now, client));
        }
        let workers_json = source.join("workers.json");
        if let Some((text, _)) = Self::read(&workers_json)? {
            let workers: Vec<EclipsWorker> = serde_json::from_str(&text).at(&workers_json)?;
            for worker in workers {
                planned.extend(Self::worker(&state, source, worker, now, client)?);
            }
        }

        let mut proposal = None;
        let items = Self::queue(dir, planned, dry_run, |item, intent| {
            if item.target == MEMORY_TARGET {
                proposal = Some(Self::propose_split(dir, intent.id)?);
            }
            Ok(())
        })?;
        if !dry_run {
            Self::mark(dir, source, now)?;
        }
        Ok(ImportReport { items, proposal })
    }

    /// Links each planned intent (or only plans it with `dry_run`); `queued` runs for those linked now.
    fn queue(
        dir: &StateDir,
        planned: Vec<Planned>,
        dry_run: bool,
        mut queued: impl FnMut(&Item, &Intent) -> Result<()>,
    ) -> Result<Vec<Item>> {
        let mut items = Vec::new();
        for Planned { mut item, intent } in planned {
            if let Some(intent) = intent {
                item.outcome = if dry_run {
                    Outcome::Planned
                } else if Intents::link(dir, &intent)? {
                    Outcome::Queued
                } else {
                    Outcome::Present
                };
                if item.outcome == Outcome::Queued {
                    queued(&item, &intent)?;
                }
            }
            items.push(item);
        }
        Ok(items)
    }

    /// The automatic first-launch import (§6.6): runs once per state dir when eclips state exists.
    pub fn first_launch(
        dir: &StateDir,
        source: &Path,
        kit: &dyn MemoryKit,
        clock: &dyn Clock,
        client: &ClientInfo,
    ) -> Result<Option<ImportReport>> {
        if Self::marker(dir).exists() || !source.is_dir() {
            return Ok(None);
        }
        Self::run(dir, source, kit, clock, client, false).map(Some)
    }

    /// `user_name` and `language` from `~/.config/eclips/config` as a TOML snippet to paste;
    /// nothing is written into the rexomp config.
    pub fn config_snippet(config: &Path) -> Option<String> {
        let text = fs::read_to_string(config).ok()?;
        let mut lines = Vec::new();
        for line in text
            .lines()
            .map(str::trim)
            .filter(|line| !line.starts_with('#'))
        {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let key = match key.trim() {
                "user_name" => "name",
                "language" => "language",
                _ => continue,
            };
            let value = value.trim().trim_matches('"');
            lines.push(format!("{key} = {}", serde_json::to_string(value).ok()?));
        }
        (!lines.is_empty()).then(|| format!("[user]\n{}\n", lines.join("\n")))
    }

    fn memory_file(
        state: &State,
        (source, target): (String, String),
        content: String,
        mtime: u64,
        now: u64,
        client: &ClientInfo,
    ) -> Planned {
        let outcome = match state.memory.get(&target) {
            Some(current) if *current == content => Some(Outcome::Present),
            Some(_) => Some(Outcome::Skipped(format!(
                "{target} exists with other content"
            ))),
            None => None,
        };
        let id = Self::id(mtime, &[&target, &content]);
        let op = Op::MemoryPut {
            path: target.clone(),
            base: None,
            content,
        };
        Self::plan(source, target, outcome, id, now, client, op)
    }

    fn master(
        state: &State,
        eclips: EclipsMaster,
        mtime: u64,
        now: u64,
        client: &ClientInfo,
    ) -> Planned {
        let source = "master.json".to_owned();
        let target = "master eclips".to_owned();
        let (Some(block), Some(rex_session)) = (eclips.block, eclips.rex_session) else {
            return Self::skipped(source, target, "missing block or rex_session".to_owned());
        };
        let master = Master {
            id: "eclips".to_owned(),
            block,
            rex_session,
            window: String::new(),
            pid: None,
            omp_session_file: eclips.omp_session_file,
            started_at: mtime,
            last_active_at: mtime,
            dashboard_block: None,
        };
        let outcome = state
            .masters
            .iter()
            .any(|m| m.id == master.id || m.block == master.block)
            .then_some(Outcome::Present);
        let id = Self::id(mtime, &["master", &master.block]);
        let op = Op::MasterStarted { master };
        Self::plan(source, target, outcome, id, now, client, op)
    }

    fn worker(
        state: &State,
        source: &Path,
        eclips: EclipsWorker,
        now: u64,
        client: &ClientInfo,
    ) -> Result<Vec<Planned>> {
        let slug = eclips.slug.clone();
        let created_at = eclips.created_at.as_deref().and_then(Utc::parse_iso);
        let wrapped_at = eclips.wrapped_at.as_deref().and_then(Utc::parse_iso);
        let status = match eclips.status.as_deref() {
            Some("active") => Some(WorkerStatus::Active),
            Some("wrapping") => Some(WorkerStatus::Wrapping),
            Some("wrapped") => Some(WorkerStatus::Wrapped),
            _ => None,
        };
        let registry = format!("worker {slug}");
        let source_name = format!("workers.json {slug}");
        let fields = (
            status,
            created_at,
            eclips.branch.clone(),
            eclips.base.clone(),
            eclips.worktree.clone(),
        );
        let (Some(status), Some(created_at), Some(branch), Some(base), Some(worktree)) = fields
        else {
            let reason = "missing status, created_at, branch, base or worktree".to_owned();
            return Ok(vec![Self::skipped(source_name, registry, reason)]);
        };
        let session = source.join("workers").join(format!("{slug}.session"));
        let omp_session_file = Self::read(&session)?.map(|(text, _)| text.trim().to_owned());
        let kind = eclips.kind.clone().unwrap_or_else(|| "Task".to_owned());
        let title = eclips.title.clone().unwrap_or_else(|| slug.clone());
        let worker = Worker {
            slug: slug.clone(),
            kind: kind.clone(),
            title: title.clone(),
            branch,
            base,
            worktree,
            location_policy: "eclips".to_owned(),
            rex_session: eclips.rex_session,
            block: eclips.block,
            window: eclips.window,
            tab: None,
            status,
            model: None,
            prepared: false,
            links: Vec::new(),
            omp_session_file,
            created_at,
            wrapped_at,
            result: eclips.result.clone(),
            spawned_by: None,
            wrap: None,
            branch_preexisting: false,
        };
        let id = Self::id(created_at, &["worker", &slug, &created_at.to_string()]);
        let outcome = state
            .workers
            .iter()
            .find(|w| w.slug == slug)
            .map(|current| {
                if current.spawned_by == Some(id) {
                    Outcome::Present
                } else {
                    Outcome::Skipped("a worker with this slug is already registered".to_owned())
                }
            });
        let op = Op::WorkerSpawned {
            worker: Box::new(worker),
        };
        let mut planned = vec![Self::plan(
            source_name.clone(),
            registry,
            outcome,
            id,
            now,
            client,
            op,
        )];

        if let (WorkerStatus::Wrapped, Some(wrapped_at)) = (status, wrapped_at) {
            let week = Utc::iso_week(wrapped_at);
            let result = eclips.result.map(|r| format!(" · {r}")).unwrap_or_default();
            let line = format!("{slug} · [{kind}] {title}{result}");
            let outcome = match state.done.get(&week).and_then(|lines| lines.get(&slug)) {
                Some(current) if *current == line => Some(Outcome::Present),
                Some(_) => Some(Outcome::Skipped(
                    "another done line for this slug".to_owned(),
                )),
                None => None,
            };
            let id = Self::id(wrapped_at, &["done", &week, &line]);
            let target = format!("work/done/{week}.md");
            let op = Op::DoneLogged { week, slug, line };
            planned.push(Self::plan(
                source_name,
                target,
                outcome,
                id,
                now,
                client,
                op,
            ));
        }
        Ok(planned)
    }

    fn plan(
        source: String,
        target: String,
        outcome: Option<Outcome>,
        id: OpId,
        now: u64,
        client: &ClientInfo,
        op: Op,
    ) -> Planned {
        let intent = outcome.is_none().then(|| Intent {
            id,
            at: now,
            client: client.clone(),
            op,
        });
        Planned {
            item: Item {
                source,
                target,
                outcome: outcome.unwrap_or(Outcome::Planned),
            },
            intent,
        }
    }

    fn skipped(source: String, target: String, reason: String) -> Planned {
        Planned {
            item: Item {
                source,
                target,
                outcome: Outcome::Skipped(reason),
            },
            intent: None,
        }
    }

    /// Same source and target, same id; the time part keeps ids roughly in source order.
    fn id(ms: u64, parts: &[&str]) -> OpId {
        let mut hasher = Sha256::new();
        for part in ["import"].iter().chain(parts) {
            hasher.update(part.as_bytes());
            hasher.update([0]);
        }
        let digest = hasher.finalize();
        let random = digest[..16]
            .iter()
            .fold(0u128, |value, byte| (value << 8) | u128::from(*byte));
        OpId::next(ms, random, None)
    }

    fn propose_split(dir: &StateDir, memory_put: OpId) -> Result<String> {
        let id = Self::id(memory_put.millis(), &["proposal", &memory_put.to_string()]);
        let message = InboxMessage {
            id: id.to_string(),
            kind: MessageKind::Proposal,
            from: "import".to_owned(),
            text: format!(
                "split {MEMORY_TARGET} into decisions, knowledge, requirements and open questions, \
                 then remove it"
            ),
            reference: Some(MEMORY_TARGET.to_owned()),
        };
        let inbox = dir.inbox_new();
        fs::create_dir_all(&inbox).at(&inbox)?;
        let file = inbox.join(format!("{id}.json"));
        let bytes = serde_json::to_vec_pretty(&message).at(&file)?;
        match Atomic::create_new(&dir.tmp(), &file, &bytes) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            other => other.at(&file)?,
        }
        Ok(message.text)
    }

    fn mark(dir: &StateDir, source: &Path, at: u64) -> Result<()> {
        let file = Self::marker(dir);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent).at(parent)?;
        }
        let marker = Marker {
            source: source.display().to_string(),
            at,
        };
        let bytes = serde_json::to_vec_pretty(&marker).at(&file)?;
        match Atomic::create_new(&dir.tmp(), &file, &bytes) {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            other => other.at(&file),
        }
    }

    fn marker(dir: &StateDir) -> PathBuf {
        dir.path().join("imports").join("eclips.json")
    }

    /// `*.md` files directly in `dir` with their mtime, in name order; none if `dir` is missing.
    fn markdown(dir: &Path) -> Result<Vec<(String, String, u64)>> {
        let entries = match fs::read_dir(dir) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            other => other.at(dir)?,
        };
        let mut files = Vec::new();
        for entry in entries {
            let entry = entry.at(dir)?;
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !name.ends_with(".md") || name.starts_with('.') {
                continue;
            }
            if let Some((content, mtime)) = Self::read(&entry.path())? {
                files.push((name, content, mtime));
            }
        }
        files.sort();
        Ok(files)
    }

    fn read(path: &Path) -> Result<Option<(String, u64)>> {
        let content = match fs::read_to_string(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other.at(path)?,
        };
        Ok(Some((content, Self::mtime(path))))
    }

    fn mtime(path: &Path) -> u64 {
        fs::metadata(path)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |elapsed| {
                u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
            })
    }
}

mod rexomp09;
pub use rexomp09::Rexomp09Import;

#[cfg(test)]
mod tests;
