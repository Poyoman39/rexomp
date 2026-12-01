//! `rexomp import rexomp09` (§12.6): worktrees that rexomp 0.x tagged in `git config
//! branch.<b>.rexomp-*` become active workers. git is only read.

use std::collections::BTreeMap;
use std::path::Path;

use rexomp_domain::clock::Clock;
use rexomp_domain::memory::MemoryKit;
use rexomp_domain::ops::{ClientInfo, Op};
use rexomp_domain::ports::{Git, PortError};
use rexomp_domain::state::{Link, State, Worker, WorkerStatus};

use super::{EclipsImport, ImportReport, Outcome, Planned};
use crate::clock::Millis;
use crate::overlay::Overlay;
use crate::paths::StateDir;

const KEYS: &str = r"^branch\..*\.(rexomp-[a-z]+|description)$";
const TYPES: [&str; 7] = ["Feat", "Fix", "Chore", "Refactor", "Docs", "Test", "Perf"];

#[derive(Debug, thiserror::Error)]
pub enum Rexomp09Error {
    #[error(transparent)]
    Store(#[from] crate::StoreError),
    #[error(transparent)]
    Git(#[from] PortError),
}

pub struct Rexomp09Import;

impl Rexomp09Import {
    pub fn run(
        dir: &StateDir,
        root: &Path,
        git: &dyn Git,
        kit: &dyn MemoryKit,
        clock: &dyn Clock,
        client: &ClientInfo,
        dry_run: bool,
    ) -> std::result::Result<ImportReport, Rexomp09Error> {
        let state = Overlay::read(dir, kit)?.state;
        let now = clock.millis();
        let mut by_branch: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for (key, value) in git.config_regexp(root, KEYS)? {
            let Some((branch, name)) = key
                .strip_prefix("branch.")
                .and_then(|rest| rest.rsplit_once('.'))
            else {
                continue;
            };
            by_branch
                .entry(branch.to_owned())
                .or_default()
                .insert(name.to_owned(), value);
        }
        let base = git.default_base(root);
        let mut planned = Vec::new();
        for worktree in git.worktrees(root)?.into_iter().skip(1) {
            let Some(branch) = worktree.branch else {
                continue;
            };
            let Some(keys) = by_branch.get(&branch) else {
                continue;
            };
            if !keys.keys().any(|key| key.starts_with("rexomp-")) {
                continue;
            }
            let slug = Self::slug(&branch);
            let source = format!("branch {branch}");
            let base = match &base {
                Ok(base) => base.clone(),
                Err(error) => {
                    let reason = format!("no base branch: {error}");
                    planned.push(EclipsImport::skipped(
                        source,
                        format!("worker {slug}"),
                        reason,
                    ));
                    continue;
                }
            };
            let created_at = EclipsImport::mtime(&worktree.path);
            if let Some(description) = keys.get("description").filter(|d| !d.trim().is_empty()) {
                let brief = format!("{}\n", description.trim_end());
                let item = (source.clone(), format!("briefs/{slug}.md"));
                planned.push(EclipsImport::memory_file(
                    &state, item, brief, created_at, now, client,
                ));
            }
            planned.push(Self::worker(
                &state,
                source,
                Self::entry(&slug, &branch, base, &worktree.path, keys, created_at),
                now,
                client,
            ));
        }
        let items = EclipsImport::queue(dir, planned, dry_run, |_, _| Ok(()))?;
        Ok(ImportReport {
            items,
            proposal: None,
        })
    }

    fn worker(
        state: &State,
        source: String,
        worker: Worker,
        now: u64,
        client: &ClientInfo,
    ) -> Planned {
        let id = EclipsImport::id(
            worker.created_at,
            &["rexomp09", &worker.slug, &worker.branch],
        );
        let outcome = state
            .workers
            .iter()
            .find(|w| w.slug == worker.slug)
            .map(|current| {
                if current.spawned_by == Some(id) {
                    Outcome::Present
                } else {
                    Outcome::Skipped("a worker with this slug is already registered".to_owned())
                }
            });
        let target = format!("worker {}", worker.slug);
        let op = Op::WorkerSpawned {
            worker: Box::new(worker),
        };
        EclipsImport::plan(source, target, outcome, id, now, client, op)
    }

    fn entry(
        slug: &str,
        branch: &str,
        base: String,
        worktree: &Path,
        keys: &BTreeMap<String, String>,
        created_at: u64,
    ) -> Worker {
        let links = keys
            .get("rexomp-ticket")
            .map(|ticket| Link {
                source: "url".to_owned(),
                id: ticket.clone(),
                url: ticket.clone(),
                title: String::new(),
            })
            .into_iter()
            .collect();
        Worker {
            slug: slug.to_owned(),
            kind: Self::kind(branch).to_owned(),
            title: Self::title(slug),
            branch: branch.to_owned(),
            base,
            worktree: worktree.display().to_string(),
            location_policy: "rexomp09".to_owned(),
            rex_session: None,
            block: None,
            window: keys.get("rexomp-tab").cloned(),
            tab: None,
            status: WorkerStatus::Active,
            model: None,
            prepared: keys
                .get("rexomp-prepared")
                .is_some_and(|value| value == "true"),
            links,
            omp_session_file: None,
            created_at,
            wrapped_at: None,
            result: None,
            spawned_by: None,
            wrap: None,
            branch_preexisting: false,
        }
    }

    /// The branch's last segment, made a valid slug (`^[a-z0-9][a-z0-9._-]*$`).
    pub fn slug(branch: &str) -> String {
        let last = branch.rsplit('/').next().unwrap_or(branch).to_lowercase();
        let slug: String = last
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || "._-".contains(c) {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let slug = slug.trim_start_matches(['.', '_', '-']);
        if slug.is_empty() {
            "worker".to_owned()
        } else {
            slug.to_owned()
        }
    }

    /// The canonical type of the branch prefix, else `Chore` (§7.2).
    pub fn kind(branch: &str) -> &'static str {
        let prefix = branch.split_once('/').map_or("", |(prefix, _)| prefix);
        TYPES
            .into_iter()
            .find(|kind| kind.eq_ignore_ascii_case(prefix))
            .unwrap_or("Chore")
    }

    /// The slug with `-_.` as spaces and its first letter upper-cased (§7.2).
    pub fn title(slug: &str) -> String {
        let words: String = slug
            .chars()
            .map(|c| if "-_.".contains(c) { ' ' } else { c })
            .collect();
        let mut chars = words.chars();
        chars
            .next()
            .map(|first| first.to_uppercase().chain(chars).collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use rexomp_domain::ops::{ClientInfo, ClientKind};
    use rexomp_domain::ports::{FetchOutcome, Git, PortError, PortResult, Status, WorktreeEntry};
    use rexomp_domain::state::WorkerStatus;
    use rexomp_memory::Kit;

    use super::Rexomp09Import;
    use crate::apply::Applier;
    use crate::clock::FixedClock;
    use crate::import::Outcome;
    use crate::intents::Intents;
    use crate::overlay::Overlay;
    use crate::paths::StateDir;

    const CLOCK: FixedClock = FixedClock(1_764_547_200_000);

    /// Read-only git with fixed worktrees and config; anything else is a test bug.
    struct FakeGit {
        worktrees: Vec<WorktreeEntry>,
        config: Vec<(String, String)>,
    }

    impl Git for FakeGit {
        fn worktrees(&self, _: &Path) -> PortResult<Vec<WorktreeEntry>> {
            Ok(self.worktrees.clone())
        }
        fn config_regexp(&self, _: &Path, _: &str) -> PortResult<Vec<(String, String)>> {
            Ok(self.config.clone())
        }
        fn default_base(&self, _: &Path) -> PortResult<String> {
            Ok("origin/main".to_owned())
        }
        fn worktree_add(
            &self,
            _: &Path,
            _: &Path,
            _: &str,
            _: &rexomp_domain::ports::WorktreeStart,
        ) -> PortResult<()> {
            unreachable!()
        }
        fn worktree_remove(&self, _: &Path, _: &Path) -> PortResult<()> {
            unreachable!()
        }
        fn worktree_prune(&self, _: &Path) -> PortResult<()> {
            unreachable!()
        }
        fn branch_exists(&self, _: &Path, _: &str) -> PortResult<bool> {
            unreachable!()
        }
        fn branch_delete(&self, _: &Path, _: &str) -> PortResult<()> {
            unreachable!()
        }
        fn branch_name_valid(&self, _: &Path, _: &str) -> PortResult<bool> {
            unreachable!()
        }
        fn status(&self, _: &Path) -> PortResult<Status> {
            unreachable!()
        }
        fn unpushed(&self, _: &Path, _: &str, _: Option<&str>) -> PortResult<Vec<String>> {
            unreachable!()
        }
        fn fetch(&self, _: &Path, _: &str, _: bool) -> FetchOutcome {
            unreachable!()
        }
        fn rev(&self, _: &Path, _: &str) -> PortResult<Option<String>> {
            unreachable!()
        }
        fn fast_forward(&self, _: &Path, _: &str) -> PortResult<()> {
            unreachable!()
        }
        fn config_get(&self, _: &Path, _: &str) -> PortResult<Option<String>> {
            Err(PortError::Refused("unused".to_owned()))
        }
    }

    fn worktree(path: &Path, branch: Option<&str>) -> WorktreeEntry {
        WorktreeEntry {
            path: path.to_owned(),
            branch: branch.map(str::to_owned),
            head: None,
            bare: false,
            prunable: false,
        }
    }

    fn fake(root: &Path) -> FakeGit {
        let config = [
            (
                "branch.feat/ENG-12-add-export.rexomp-ticket",
                "https://t/ENG-12",
            ),
            ("branch.feat/ENG-12-add-export.rexomp-tab", "window:9"),
            ("branch.feat/ENG-12-add-export.rexomp-prepared", "true"),
            (
                "branch.feat/ENG-12-add-export.description",
                "Add a CSV export.\nKeep it small.",
            ),
            (
                "branch.fix/login.description",
                "only a description, not tagged by rexomp",
            ),
        ];
        FakeGit {
            worktrees: vec![
                worktree(root, Some("main")),
                worktree(&root.join("wt-export"), Some("feat/ENG-12-add-export")),
                worktree(&root.join("wt-login"), Some("fix/login")),
                worktree(&root.join("wt-detached"), None),
            ],
            config: config
                .into_iter()
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect(),
        }
    }

    fn client() -> ClientInfo {
        ClientInfo {
            kind: ClientKind::Cli,
            pid: 1,
            role: None,
            block: None,
        }
    }

    #[test]
    fn a_tagged_worktree_becomes_an_active_worker_with_its_brief() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("state"));
        let git = fake(tmp.path());
        let run =
            |dry_run| Rexomp09Import::run(&dir, tmp.path(), &git, &Kit, &CLOCK, &client(), dry_run);

        let plan = run(true).unwrap();
        assert_eq!(plan.items.len(), 2);
        assert!(!dir.path().exists());
        let report = run(false).unwrap();
        assert!(
            report
                .items
                .iter()
                .all(|item| item.outcome == Outcome::Queued)
        );
        Applier::open(&dir, &CLOCK, &Kit).unwrap().drain().unwrap();

        let state = Overlay::read(&dir, &Kit).unwrap().state;
        let worker = &state.workers[0];
        assert_eq!(state.workers.len(), 1);
        assert_eq!(
            (worker.slug.as_str(), worker.kind.as_str()),
            ("eng-12-add-export", "Feat")
        );
        assert_eq!(worker.title, "Eng 12 add export");
        assert_eq!(worker.status, WorkerStatus::Active);
        assert_eq!(worker.window.as_deref(), Some("window:9"));
        assert!(worker.prepared);
        assert_eq!(worker.links[0].url, "https://t/ENG-12");
        assert_eq!(
            worker.worktree,
            tmp.path().join("wt-export").display().to_string()
        );
        assert_eq!(
            state.memory["briefs/eng-12-add-export.md"],
            "Add a CSV export.\nKeep it small.\n"
        );

        let again = run(false).unwrap();
        assert!(
            again
                .items
                .iter()
                .all(|item| item.outcome == Outcome::Present)
        );
        assert!(Intents::list(&dir).unwrap().is_empty());
    }

    #[test]
    fn slugs_types_and_titles_follow_the_spawn_rules() {
        assert_eq!(Rexomp09Import::slug("feat/Ünï code"), "n--code");
        assert_eq!(Rexomp09Import::slug("refactor/.hidden"), "hidden");
        assert_eq!(Rexomp09Import::kind("PERF/x"), "Perf");
        assert_eq!(Rexomp09Import::kind("wip/x"), "Chore");
        assert_eq!(Rexomp09Import::title("a_b.c-d"), "A b c d");
    }

    #[test]
    fn reads_tags_from_a_real_repository() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let git = |args: &[&str]| {
            let output = Command::new("git")
                .arg("-C")
                .arg(&root)
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["commit", "-q", "--allow-empty", "-m", "a"]);
        let wt: PathBuf = root.join("wt");
        git(&[
            "worktree",
            "add",
            "-q",
            "-b",
            "fix/crash",
            wt.to_str().unwrap(),
        ]);
        git(&["config", "branch.fix/crash.rexomp-tab", "window:1"]);

        let dir = StateDir::new(root.join("state"));
        let port = rexomp_git::GitCli::new(rexomp_git::GitDeadlines::default());
        let report =
            Rexomp09Import::run(&dir, &root, &port, &Kit, &CLOCK, &client(), true).unwrap();
        assert_eq!(report.items.len(), 1);
        assert_eq!(report.items[0].target, "worker crash");
    }
}
