//! Fakes of the gh and Rex ports and a scratch project with a real git repo and bare origin.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rexomp_domain::checks::Checks;
use rexomp_domain::layout::sim::Sim;
use rexomp_domain::layout::{Dir, Layout, Place, RexView, SubagentLayout};
use rexomp_domain::ops::{ClientInfo, ClientKind, Op};
use rexomp_domain::ports::{
    AppClient, Block, BlockPlace, BlockSize, Change, Created, FetchOutcome, Gh, Git, PortError,
    PortResult, Pr, PrState, Rex, SessionInfo, Side, Status, Terminal, WorktreeEntry,
    WorktreeStart,
};
use rexomp_domain::state::{Sub, SubCaller, SubStatus};
use rexomp_memory::Kit;
use rexomp_plugin::api::{Context, NoServices};
use rexomp_plugin::catalog::Catalog;
use rexomp_plugin::external::ProcessSpawner;
use rexomp_plugin::host::{Plugins, Setup};
use rexomp_store::clock::FixedClock;
use rexomp_store::paths::StateDir;
use tempfile::TempDir;

use super::{Console, Ctx, Env};

pub const SESSION: &str = "session:s";
pub const MASTER: &str = "block:master";
pub const CLOCK: FixedClock = FixedClock(1_764_547_200_000);
const TAB_COLUMNS: u16 = 240;
const TAB_ROWS: u16 = 60;

#[derive(Default, Debug)]
pub struct Lines {
    pub out: Vec<String>,
    pub warn: Vec<String>,
}

impl Console for Lines {
    fn out(&mut self, line: &str) {
        self.out.push(line.to_owned());
    }
    fn warn(&mut self, line: &str) {
        self.warn.push(line.to_owned());
    }
}

/// gh answering the same thing for every branch.
pub struct FakeGh(pub Mutex<PortResult<Option<Pr>>>);

impl FakeGh {
    pub fn none() -> FakeGh {
        FakeGh(Mutex::new(Ok(None)))
    }

    pub fn set(&self, answer: PortResult<Option<Pr>>) {
        *self.0.lock().unwrap() = answer;
    }

    pub fn pr(state: PrState) -> PortResult<Option<Pr>> {
        Ok(Some(Pr {
            number: 9,
            state,
            url: "https://example.invalid/9".to_owned(),
            title: "T".to_owned(),
            head: String::new(),
            is_draft: false,
            review_decision: String::new(),
            updated_at: String::new(),
            checks: Checks::default(),
        }))
    }

    /// gh blackholed: the adapter's 5 s deadline expired.
    pub fn timeout() -> PortResult<Option<Pr>> {
        Err(PortError::Timeout {
            cmd: "gh pr list".to_owned(),
            after_ms: 5000,
        })
    }
}

impl Gh for FakeGh {
    fn pr_for_branch(&self, _: &Path, branch: &str) -> PortResult<Option<Pr>> {
        assert_ne!(branch, "HEAD");
        self.0.lock().unwrap().clone()
    }

    fn prs_by_branch(&self, _: &Path, branches: &[&str]) -> PortResult<BTreeMap<String, Pr>> {
        self.0.lock().unwrap().clone().map(|pr| {
            pr.map(|pr| {
                branches
                    .iter()
                    .map(|branch| ((*branch).to_owned(), pr.clone()))
                    .collect()
            })
            .unwrap_or_default()
        })
    }
}

/// One Rex session holding live blocks, each window's layout simulated by [`Sim`]; records
/// every terminal it was asked to open and every resize.
#[derive(Default)]
pub struct FakeRex {
    pub blocks: Mutex<BTreeSet<String>>,
    pub opened: Mutex<Vec<Terminal>>,
    pub renamed: Mutex<Vec<(String, String)>>,
    /// `(window, after)` of each `window_move_after`.
    pub moved: Mutex<Vec<(String, String)>>,
    pub resized: Mutex<Vec<(String, String, f64)>>,
    windows: Mutex<Vec<Sim>>,
    next: Mutex<u32>,
    pub down: Mutex<bool>,
    /// Rex up, but opening windows fails.
    pub no_windows: Mutex<bool>,
    pub unshown: Mutex<bool>,
    pub apps: Mutex<Vec<AppClient>>,
    /// `(client, session, window)` of each `session.select`; never a real app here.
    pub selected: Mutex<Vec<(String, String, String)>>,
    /// The Rex app's own resize of each new `split` to this ratio, as the real app may do.
    pub app_ratio: Mutex<Option<f64>>,
    /// Blocks whose foreground program is not rexomp.
    pub foreground: Mutex<BTreeMap<String, String>>,
    /// In order.
    pub closed: Mutex<Vec<String>>,
}

impl FakeRex {
    pub fn new() -> FakeRex {
        let rex = FakeRex::default();
        rex.blocks.lock().unwrap().insert(MASTER.to_owned());
        rex.windows
            .lock()
            .unwrap()
            .push(Sim::new(SESSION, "window:master", MASTER));
        rex
    }

    /// Runs `change` on the window holding `block` (or the split `block`).
    fn in_window<T>(
        &self,
        block: &str,
        change: impl Fn(&mut Sim) -> Result<T, String>,
    ) -> PortResult<T> {
        let mut windows = self.windows.lock().unwrap();
        let mut last = Self::missing(block);
        for sim in windows.iter_mut() {
            match change(sim) {
                Ok(value) => return Ok(value),
                Err(error) => {
                    last = PortError::Failed {
                        cmd: "rex".to_owned(),
                        code: 1,
                        stderr: error,
                    }
                }
            }
        }
        Err(last)
    }

    /// The layout as Rex would show it, for assertions.
    pub fn view(&self) -> RexView {
        self.session_view(SESSION).unwrap()
    }

    pub fn alive(&self, block: &str) -> bool {
        self.blocks.lock().unwrap().contains(block)
    }

    fn id(&self, kind: &str) -> String {
        let mut next = self.next.lock().unwrap();
        *next += 1;
        format!("{kind}:{}", *next)
    }

    fn up(&self) -> PortResult<()> {
        if *self.down.lock().unwrap() {
            return Err(PortError::Unavailable {
                cmd: "rex".to_owned(),
                reason: "no server".to_owned(),
            });
        }
        Ok(())
    }

    fn missing(block: &str) -> PortError {
        PortError::Failed {
            cmd: "rex".to_owned(),
            code: 1,
            stderr: format!("no block {block}"),
        }
    }
}

impl Rex for FakeRex {
    fn block_inspect(&self, block: &str) -> PortResult<BlockPlace> {
        self.up()?;
        if !self.alive(block) {
            return Err(Self::missing(block));
        }
        Ok(BlockPlace {
            session_id: SESSION.to_owned(),
            block: Block {
                block_id: block.to_owned(),
                window_id: "window:w".to_owned(),
                label: String::new(),
            },
        })
    }
    /// One session: every block and session id resolves to it.
    fn session_inspect(&self, _: &str) -> PortResult<SessionInfo> {
        self.up()?;
        Ok(SessionInfo {
            session_id: SESSION.to_owned(),
            label: "scratch".to_owned(),
            active_window_id: None,
            windows: Vec::new(),
        })
    }
    fn session_rename(&self, session: &str, label: &str) -> PortResult<()> {
        self.renamed
            .lock()
            .unwrap()
            .push((session.to_owned(), label.to_owned()));
        Ok(())
    }
    fn block_ls(&self, _: &str) -> PortResult<Vec<Block>> {
        self.up()?;
        Ok(self
            .blocks
            .lock()
            .unwrap()
            .iter()
            .map(|block| Block {
                block_id: block.clone(),
                window_id: String::new(),
                label: String::new(),
            })
            .collect())
    }
    fn window_new(&self, _: &str, terminal: &Terminal) -> PortResult<Created> {
        self.up()?;
        if *self.no_windows.lock().unwrap() {
            return Err(PortError::Timeout {
                cmd: "rex window new".to_owned(),
                after_ms: 3000,
            });
        }
        let block = self.id("block");
        let window = self.id("window");
        self.blocks.lock().unwrap().insert(block.clone());
        self.windows
            .lock()
            .unwrap()
            .push(Sim::new(SESSION, &window, &block));
        self.opened.lock().unwrap().push(terminal.clone());
        Ok(Created {
            window_id: Some(window),
            block_ids: vec![block],
        })
    }
    fn window_rename(&self, _: &str, window: &str, label: &str) -> PortResult<()> {
        self.renamed
            .lock()
            .unwrap()
            .push((window.to_owned(), label.to_owned()));
        Ok(())
    }
    fn window_move_after(&self, _: &str, window: &str, after: &str) -> PortResult<()> {
        self.up()?;
        self.moved
            .lock()
            .unwrap()
            .push((window.to_owned(), after.to_owned()));
        Ok(())
    }
    fn window_close(&self, _: &str, _: &str) -> PortResult<()> {
        Ok(())
    }
    fn split(
        &self,
        _: &str,
        anchor: &str,
        side: Side,
        ratio: u8,
        terminal: &Terminal,
    ) -> PortResult<String> {
        self.up()?;
        if !self.alive(anchor) {
            return Err(Self::missing(anchor));
        }
        let app = *self.app_ratio.lock().unwrap();
        let block = self.in_window(anchor, |sim| {
            let block = sim.split(anchor, side, ratio)?;
            if let Some(app) = app {
                let (dir, before, after) = match side {
                    Side::Right => (Dir::Horizontal, anchor, block.as_str()),
                    Side::Left => (Dir::Horizontal, block.as_str(), anchor),
                    Side::Below => (Dir::Vertical, anchor, block.as_str()),
                    Side::Above => (Dir::Vertical, block.as_str(), anchor),
                };
                sim.resize(before, after, dir, app)?;
            }
            Ok(block)
        })?;
        self.blocks.lock().unwrap().insert(block.clone());
        self.opened.lock().unwrap().push(terminal.clone());
        Ok(block)
    }
    fn session_view(&self, _: &str) -> PortResult<RexView> {
        self.up()?;
        let windows = self.windows.lock().unwrap();
        Ok(RexView {
            session_id: SESSION.to_owned(),
            revision: windows.iter().map(|sim| sim.revision).sum(),
            windows: windows.iter().flat_map(|sim| sim.view().windows).collect(),
        })
    }
    fn new_split(
        &self,
        _: &str,
        anchor: &str,
        dir: Dir,
        side: Place,
        ratio: Option<f64>,
        terminal: &Terminal,
    ) -> PortResult<String> {
        self.up()?;
        let block = self.in_window(anchor, |sim| {
            sim.new_split(anchor, dir, side, ratio.unwrap_or(0.5))
        })?;
        self.blocks.lock().unwrap().insert(block.clone());
        self.opened.lock().unwrap().push(terminal.clone());
        Ok(block)
    }
    fn resize_pane(
        &self,
        _: &str,
        before: &str,
        after: &str,
        dir: Dir,
        ratio: f64,
    ) -> PortResult<()> {
        self.in_window(before, |sim| sim.resize(before, after, dir, ratio))?;
        self.resized
            .lock()
            .unwrap()
            .push((before.to_owned(), after.to_owned(), ratio));
        Ok(())
    }
    fn block_new_detached(
        &self,
        _: &str,
        cwd: &Path,
        argv: &[String],
        _: &[(String, String)],
        name: &str,
    ) -> PortResult<String> {
        self.up()?;
        let block = self.id("block");
        self.blocks.lock().unwrap().insert(block.clone());
        self.opened.lock().unwrap().push(Terminal {
            label: name.to_owned(),
            cwd: cwd.to_owned(),
            argv: argv.to_vec(),
            focus: false,
        });
        Ok(block)
    }
    fn block_move(&self, block: &str, beside: &str, direction: Side) -> PortResult<()> {
        self.block_detach(block)?;
        let (dir, side) = match direction {
            Side::Right => (Dir::Horizontal, Place::After),
            Side::Left => (Dir::Horizontal, Place::Before),
            Side::Below => (Dir::Vertical, Place::After),
            Side::Above => (Dir::Vertical, Place::Before),
        };
        self.in_window(beside, |sim| sim.place(block, beside, dir, side, 0.5))
    }
    fn block_to_tab(&self, block: &str) -> PortResult<String> {
        self.block_detach(block)?;
        let window = self.id("window");
        self.windows
            .lock()
            .unwrap()
            .push(Sim::new(SESSION, &window, block));
        Ok(window)
    }
    fn block_detach(&self, block: &str) -> PortResult<()> {
        self.up()?;
        if !self.alive(block) {
            return Err(Self::missing(block));
        }
        let _ = self.in_window(block, |sim| sim.close(block));
        Ok(())
    }
    fn block_rename(&self, block: &str, label: &str) -> PortResult<()> {
        self.renamed
            .lock()
            .unwrap()
            .push((block.to_owned(), label.to_owned()));
        Ok(())
    }
    fn block_zoom(&self, _block: &str) -> PortResult<()> {
        Ok(())
    }

    fn block_close(&self, block: &str) -> PortResult<()> {
        if self.blocks.lock().unwrap().remove(block) {
            self.closed.lock().unwrap().push(block.to_owned());
            let _ = self.in_window(block, |sim| sim.close(block));
            Ok(())
        } else {
            Err(Self::missing(block))
        }
    }
    fn block_send(&self, block: &str, _: &str, _: Option<&str>) -> PortResult<()> {
        self.up()?;
        if self.alive(block) {
            Ok(())
        } else {
            Err(Self::missing(block))
        }
    }
    fn block_size(&self, block: &str) -> PortResult<BlockSize> {
        self.up()?;
        if *self.unshown.lock().unwrap() {
            return Ok(BlockSize {
                columns: 80,
                rows: 24,
            });
        }
        let rect = self
            .view()
            .tree_of(block)
            .and_then(|tree| tree.rect(block))
            .ok_or_else(|| Self::missing(block))?;
        Ok(BlockSize {
            columns: (rect.w * f64::from(TAB_COLUMNS)).round() as u16,
            rows: (rect.h * f64::from(TAB_ROWS)).round() as u16,
        })
    }
    fn block_foreground(&self, block: &str) -> PortResult<String> {
        self.up()?;
        if !self.alive(block) {
            return Err(Self::missing(block));
        }
        let foreground = self.foreground.lock().unwrap();
        Ok(foreground
            .get(block)
            .map_or_else(|| "rexomp".to_owned(), String::clone))
    }
    fn apps(&self) -> PortResult<Vec<AppClient>> {
        self.up()?;
        Ok(self.apps.lock().unwrap().clone())
    }
    fn select(&self, client: &str, session: &str, window: &str) -> PortResult<()> {
        self.up()?;
        self.selected.lock().unwrap().push((
            client.to_owned(),
            session.to_owned(),
            window.to_owned(),
        ));
        Ok(())
    }
}

/// git in memory; worktree dirs are real so the lifecycle's own checks see them.
pub struct FakeGit {
    pub state: Mutex<GitState>,
}

pub struct GitState {
    pub root: PathBuf,
    /// The main checkout's branch and cleanliness.
    pub head: String,
    pub root_dirty: bool,
    pub branches: BTreeSet<String>,
    pub worktrees: BTreeMap<PathBuf, String>,
    pub dirty: BTreeSet<PathBuf>,
    pub unpushed: BTreeMap<String, Vec<String>>,
    pub fetch_ok: bool,
    /// Branches only on origin (a colleague's), visible after a fetch.
    pub remote_branches: BTreeSet<String>,
    /// How each worktree was started, in order.
    pub starts: Vec<(String, WorktreeStart)>,
    /// Whether origin/main is a fast-forward of the main checkout, and whether it moved.
    pub behind: bool,
}

impl FakeGit {
    pub fn new(root: &Path) -> FakeGit {
        FakeGit {
            state: Mutex::new(GitState {
                root: root.to_owned(),
                head: "main".to_owned(),
                root_dirty: false,
                branches: BTreeSet::from(["main".to_owned()]),
                worktrees: BTreeMap::new(),
                dirty: BTreeSet::new(),
                unpushed: BTreeMap::new(),
                fetch_ok: true,
                remote_branches: BTreeSet::new(),
                starts: Vec::new(),
                behind: false,
            }),
        }
    }

    pub fn with<T>(&self, change: impl FnOnce(&mut GitState) -> T) -> T {
        change(&mut self.state.lock().unwrap())
    }

    fn failed(stderr: &str) -> PortError {
        PortError::Failed {
            cmd: "git".to_owned(),
            code: 128,
            stderr: stderr.to_owned(),
        }
    }
}

impl Git for FakeGit {
    fn worktrees(&self, _: &Path) -> PortResult<Vec<WorktreeEntry>> {
        let state = self.state.lock().unwrap();
        let main = (state.root.clone(), state.head.clone());
        Ok(std::iter::once(main)
            .chain(
                state
                    .worktrees
                    .iter()
                    .map(|(path, branch)| (path.clone(), branch.clone())),
            )
            .map(|(path, branch)| WorktreeEntry {
                path,
                branch: (!branch.is_empty()).then_some(branch),
                head: None,
                bare: false,
                prunable: false,
            })
            .collect())
    }
    fn worktree_add(
        &self,
        _: &Path,
        path: &Path,
        branch: &str,
        start: &WorktreeStart,
    ) -> PortResult<()> {
        let mut state = self.state.lock().unwrap();
        let created = state.branches.insert(branch.to_owned());
        let ok = match start {
            WorktreeStart::New { .. } => created,
            WorktreeStart::Existing => !created && !state.worktrees.values().any(|b| b == branch),
            WorktreeStart::Tracking => created && state.remote_branches.contains(branch),
        };
        if !ok {
            if created {
                state.branches.remove(branch);
            }
            return Err(Self::failed("cannot add that worktree"));
        }
        state.starts.push((branch.to_owned(), start.clone()));
        fs::create_dir_all(path).unwrap();
        fs::write(path.join(".git"), "gitdir: fake\n").unwrap();
        state.worktrees.insert(path.to_owned(), branch.to_owned());
        Ok(())
    }
    fn worktree_add_detached(&self, _: &Path, path: &Path, _: &str) -> PortResult<()> {
        fs::create_dir_all(path).unwrap();
        fs::write(path.join(".git"), "gitdir: fake\n").unwrap();
        self.state
            .lock()
            .unwrap()
            .worktrees
            .insert(path.to_owned(), String::new());
        Ok(())
    }
    fn worktree_move(&self, _: &Path, from: &Path, to: &Path) -> PortResult<()> {
        let mut state = self.state.lock().unwrap();
        let branch = state
            .worktrees
            .remove(from)
            .ok_or_else(|| Self::failed("not a worktree"))?;
        fs::rename(from, to).unwrap();
        state.worktrees.insert(to.to_owned(), branch);
        Ok(())
    }
    fn switch_new(&self, worktree: &Path, branch: &str, _: &str) -> PortResult<()> {
        let mut state = self.state.lock().unwrap();
        if !state.branches.insert(branch.to_owned()) {
            return Err(Self::failed("branch already exists"));
        }
        state
            .worktrees
            .insert(worktree.to_owned(), branch.to_owned());
        Ok(())
    }
    /// Forgets worktrees whose `.git` is gone, as git does.
    fn worktree_prune(&self, _: &Path) -> PortResult<()> {
        let mut state = self.state.lock().unwrap();
        state.worktrees.retain(|path, _| path.join(".git").exists());
        Ok(())
    }
    fn branch_exists(&self, _: &Path, branch: &str) -> PortResult<bool> {
        Ok(self.state.lock().unwrap().branches.contains(branch))
    }
    fn branch_delete(&self, _: &Path, branch: &str) -> PortResult<()> {
        let mut state = self.state.lock().unwrap();
        if state.worktrees.values().any(|b| b == branch) {
            return Err(Self::failed("cannot delete branch used by worktree"));
        }
        state.branches.remove(branch);
        Ok(())
    }
    fn branch_name_valid(&self, _: &Path, branch: &str) -> PortResult<bool> {
        Ok(!branch.is_empty() && !branch.contains("..") && !branch.contains(' '))
    }
    fn status(&self, path: &Path) -> PortResult<Status> {
        let state = self.state.lock().unwrap();
        let (branch, dirty) = if path == state.root {
            (Some(state.head.clone()), state.root_dirty)
        } else {
            (
                state.worktrees.get(path).cloned(),
                state.dirty.contains(path),
            )
        };
        Ok(Status {
            branch,
            changes: if dirty {
                vec![Change {
                    code: ['.', 'M'],
                    path: "README".to_owned(),
                }]
            } else {
                Vec::new()
            },
            untracked: if dirty {
                vec!["dirty.txt".to_owned()]
            } else {
                Vec::new()
            },
            ..Status::default()
        })
    }
    fn unpushed(&self, repo: &Path, rev: &str, _: Option<&str>) -> PortResult<Vec<String>> {
        let state = self.state.lock().unwrap();
        let branch = if rev == "HEAD" {
            state
                .worktrees
                .get(repo)
                .cloned()
                .unwrap_or_else(|| state.head.clone())
        } else {
            rev.to_owned()
        };
        Ok(state.unpushed.get(&branch).cloned().unwrap_or_default())
    }
    fn fetch(&self, _: &Path, refspec: &str, _: bool) -> FetchOutcome {
        let state = self.state.lock().unwrap();
        let known =
            refspec.is_empty() || refspec == "main" || state.remote_branches.contains(refspec);
        if state.fetch_ok && known {
            FetchOutcome::Fetched
        } else {
            FetchOutcome::Stale
        }
    }
    fn rev(&self, _: &Path, rev: &str) -> PortResult<Option<String>> {
        let state = self.state.lock().unwrap();
        if let Some(branch) = rev.strip_prefix("refs/remotes/origin/") {
            return Ok(state
                .remote_branches
                .contains(branch)
                .then(|| "cccccccc".to_owned()));
        }
        Ok(Some(
            if rev == "HEAD" && state.behind {
                "aaaaaaaa"
            } else {
                "bbbbbbbb"
            }
            .to_owned(),
        ))
    }
    fn fast_forward(&self, _: &Path, _: &str) -> PortResult<()> {
        self.state.lock().unwrap().behind = false;
        Ok(())
    }
    fn default_base(&self, _: &Path) -> PortResult<String> {
        Ok("origin/main".to_owned())
    }
    fn config_regexp(&self, _: &Path, _: &str) -> PortResult<Vec<(String, String)>> {
        Ok(Vec::new())
    }
}

/// A scratch project `demo` with a state dir and a config dir.
pub struct Scratch {
    _tmp: TempDir,
    pub base: PathBuf,
    pub root: PathBuf,
    pub dir: StateDir,
    pub config: PathBuf,
    pub git: FakeGit,
    pub gh: FakeGh,
    pub rex: FakeRex,
    /// The built-in `scripts` plugin: the project's `init.sh`.
    pub plugins: Plugins,
}

impl Scratch {
    pub fn new() -> Scratch {
        let tmp = tempfile::tempdir().unwrap();
        let base = fs::canonicalize(tmp.path()).unwrap();
        let root = base.join("demo");
        fs::create_dir(&root).unwrap();
        let plugins = Plugins::new(Setup {
            enabled: vec!["scripts".to_owned()],
            catalog: Catalog::discover(&base.join("config/plugins")),
            configs: Default::default(),
            context: Context {
                project: "demo".to_owned(),
                root: root.clone(),
                state: base.join("state"),
                config: base.join("config"),
                worktrees: None,
                agents: Vec::new(),
            },
            services: Arc::new(NoServices),
            clock: Arc::new(rexomp_store::clock::SystemClock),
            spawner: Arc::new(ProcessSpawner),
            logs: base.join("logs"),
            route: None,
        });
        Scratch {
            git: FakeGit::new(&root),
            root,
            dir: StateDir::new(base.join("state")),
            config: base.join("config"),
            base,
            _tmp: tmp,
            gh: FakeGh::none(),
            rex: FakeRex::new(),
            plugins,
        }
    }

    /// Plugins of the test's own making, instead of `scripts`.
    pub fn with_plugins(mut self, plugins: Vec<Arc<dyn rexomp_plugin::api::Plugin>>) -> Scratch {
        self.plugins = Plugins::of(plugins);
        self
    }

    pub fn with_init(self, script: &str) -> Scratch {
        let dir = self.config.join("projects").join("demo");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("init.sh"), script).unwrap();
        self
    }

    /// A caller in the master pane.
    pub fn master(&self) -> Ctx<'_> {
        self.ctx(Env {
            rex_block: Some(MASTER.to_owned()),
            ..self.env()
        })
    }

    /// A caller in the rexompTab pane of `slug`, at `block`.
    pub fn rexomp_tab(&self, slug: &str, block: &str) -> Ctx<'_> {
        self.ctx(Env {
            rex_block: Some(block.to_owned()),
            role: Some("rexomp_tab".to_owned()),
            slug: Some(slug.to_owned()),
            ..self.env()
        })
    }

    /// A caller in the main checkout's shell, outside Rex.
    pub fn shell(&self) -> Ctx<'_> {
        self.ctx(self.env())
    }

    /// A caller in an agent pane of `role` (ask, setup, dashboard, master), with `REXOMP_ASK`.
    pub fn agent(&self, role: &str, ask: Option<&str>) -> Ctx<'_> {
        self.ctx(Env {
            role: Some(role.to_owned()),
            ask: ask.map(str::to_owned),
            ..self.env()
        })
    }

    fn env(&self) -> Env {
        Env {
            rex_block: None,
            role: None,
            slug: None,
            ask: None,
            trigger: None,
            bin: PathBuf::from("/usr/bin/true"),
            forward: vec![("PATH".to_owned(), "/usr/bin:/bin".to_owned())],
            config_dir: self.config.clone(),
        }
    }

    fn ctx(&self, env: Env) -> Ctx<'_> {
        Ctx {
            dir: &self.dir,
            root: self.root.clone(),
            project: "demo".to_owned(),
            git: &self.git,
            gh: &self.gh,
            rex: &self.rex,
            kit: &Kit,
            clock: &CLOCK,
            client: ClientInfo {
                kind: ClientKind::Cli,
                pid: 1,
                role: None,
                block: None,
            },
            env,
            subagent_pane_percent: Layout::DEFAULT_AGENT_COLUMN_PERCENT,
            subagent_layout: SubagentLayout::Auto,
            plugins: &self.plugins,
            pause: |_| {},
        }
    }

    /// A running sub of the agent in `block`, queued as its start would.
    pub fn start_sub(&self, id: &str, block: &str, slug: Option<&str>) {
        let caller = SubCaller {
            block: block.to_owned(),
            role: slug.map_or("master", |_| "rexomp_tab").to_owned(),
            slug: slug.map(str::to_owned),
        };
        let sub = Box::new(Sub {
            id: id.to_owned(),
            name: "coder".to_owned(),
            title: None,
            caller,
            agent: "omp".to_owned(),
            model: None,
            effort: None,
            write: true,
            cwd: self.root.display().to_string(),
            rex_session: SESSION.to_owned(),
            block: None,
            status: SubStatus::Starting,
            session: None,
            transcript: None,
            started_at: 1,
            resumed_at: None,
            ended_at: None,
            answer: None,
        });
        self.shell().queue(Op::SubStarted { sub }).unwrap();
    }

    pub fn worktree(&self, slug: &str) -> PathBuf {
        self.base.join(format!("demo-{slug}"))
    }

    pub fn brief(&self, text: &str) -> PathBuf {
        let path = self.base.join("brief.md");
        fs::write(&path, text).unwrap();
        path
    }
}
