//! Project identity and state paths (§12.4).

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use rexomp_domain::state::Doc;
use sha2::{Digest, Sha256};

use crate::error::{At, Result, StoreError};

/// Env var naming the state dir directly; panes inherit it (§4.3).
pub const STATE_ENV: &str = "REXOMP_STATE";

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Project {
    /// Realpath of the main checkout.
    pub root: PathBuf,
    /// `<basename>-<first 6 hex of sha256(root)>`.
    pub id: String,
    /// `<basename>`, for display.
    pub name: String,
}

impl Project {
    /// The main checkout holding `cwd`, also from a linked worktree; `None` outside git.
    pub fn root(cwd: &Path) -> Option<PathBuf> {
        let cwd = fs::canonicalize(cwd).ok()?;
        cwd.ancestors().find_map(Self::root_at)
    }

    pub fn discover(cwd: &Path) -> Option<Project> {
        Self::root(cwd).map(|root| Self::at(&root))
    }

    pub fn at(root: &Path) -> Project {
        let name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "root".to_owned());
        let digest = Sha256::digest(root.as_os_str().as_bytes());
        let hex: String = digest[..3]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Project {
            root: root.to_owned(),
            id: format!("{name}-{hex}"),
            name,
        }
    }

    pub fn git_dir(worktree: &Path) -> Option<PathBuf> {
        let dot_git = worktree.join(".git");
        if dot_git.is_dir() {
            return Some(dot_git);
        }
        let text = fs::read_to_string(&dot_git).ok()?;
        Some(worktree.join(text.strip_prefix("gitdir:")?.trim()))
    }

    /// Same answer as `git rev-parse --git-common-dir` (§12.4) without a subprocess.
    fn root_at(dir: &Path) -> Option<PathBuf> {
        let git_dir = Self::git_dir(dir)?;
        let common = match fs::read_to_string(git_dir.join("commondir")) {
            Ok(relative) => git_dir.join(relative.trim()),
            Err(_) => git_dir,
        };
        let common = fs::canonicalize(common).ok()?;
        if common.file_name()? == ".git" {
            common.parent().map(Path::to_owned)
        } else {
            Some(dir.to_owned())
        }
    }
}

/// One project's state dir, `0700`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct StateDir {
    path: PathBuf,
}

impl StateDir {
    pub fn new(path: impl Into<PathBuf>) -> StateDir {
        StateDir { path: path.into() }
    }

    /// `$REXOMP_STATE`, else `$XDG_STATE_HOME/rexomp/<project id>/` for the repo holding `cwd`.
    pub fn from_env(cwd: &Path) -> Result<StateDir> {
        Self::locate(
            cwd,
            std::env::var_os(STATE_ENV),
            std::env::var_os("XDG_STATE_HOME"),
            std::env::home_dir(),
        )
    }

    pub fn locate(
        cwd: &Path,
        state: Option<OsString>,
        xdg_state_home: Option<OsString>,
        home: Option<PathBuf>,
    ) -> Result<StateDir> {
        if let Some(state) = state.filter(|state| !state.is_empty()) {
            return Ok(StateDir::new(state));
        }
        let project = Project::discover(cwd).ok_or(StoreError::NoProject)?;
        let base = xdg_state_home
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home.map(|home| home.join(".local").join("state")))
            .ok_or(StoreError::NoHome)?;
        Ok(StateDir::new(base.join("rexomp").join(project.id)))
    }

    /// Creates the dir tree; the state dir and its subdirs are private to the user.
    pub fn create(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).at(parent)?;
        }
        let mut builder = DirBuilder::new();
        builder.recursive(true).mode(0o700);
        for dir in [&self.path, &self.rejected(), &self.tmp(), &self.logs()] {
            builder.create(dir).at(dir)?;
        }
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn doc(&self, doc: Doc) -> PathBuf {
        self.path.join(doc.file_name())
    }

    pub fn intents(&self) -> PathBuf {
        self.path.join("intents")
    }

    pub fn rejected(&self) -> PathBuf {
        self.intents().join("rejected")
    }

    /// Staging dir for atomic writes, on the same filesystem as their targets.
    pub fn tmp(&self) -> PathBuf {
        self.path.join("tmp")
    }

    pub fn journal(&self) -> PathBuf {
        self.path.join("journal.jsonl")
    }

    pub fn journal_rotated(&self) -> PathBuf {
        self.path.join("journal.1.jsonl")
    }

    pub fn applied_index(&self) -> PathBuf {
        self.path.join("applied.idx")
    }

    pub fn core_lock(&self) -> PathBuf {
        self.path.join("core.lock")
    }

    pub fn spawn_stamp(&self) -> PathBuf {
        self.path.join("core.spawn")
    }

    pub fn logs(&self) -> PathBuf {
        self.path.join("logs")
    }

    pub fn core_log(&self) -> PathBuf {
        self.logs().join("core.log")
    }

    /// The memory tree (§6.2): in the state dir, never in the repository (P10).
    pub fn memory(&self) -> PathBuf {
        self.path.join("memory")
    }

    /// `core.sock`, or `/tmp/rexomp-<uid>/<id>.sock` when that path is too long for a Unix
    /// socket (macOS allows 104 bytes, §12.4).
    pub fn socket(&self) -> PathBuf {
        let path = self.path.join("core.sock");
        if path.as_os_str().len() <= 100 {
            return path;
        }
        let uid = fs::metadata(&self.path).map_or(0, |meta| {
            use std::os::unix::fs::MetadataExt;
            meta.uid()
        });
        let name = self
            .path
            .file_name()
            .map_or_else(|| "core".into(), |n| n.to_os_string());
        PathBuf::from(format!("/tmp/rexomp-{uid}"))
            .join(name)
            .with_extension("sock")
    }

    pub fn inbox_new(&self) -> PathBuf {
        self.path.join("inbox").join("new")
    }

    /// A sub's `task.md` and `answer.md`.
    pub fn sub(&self, id: &str) -> PathBuf {
        self.path.join("subs").join(id)
    }

    pub fn triggers(&self) -> PathBuf {
        self.path.join("triggers")
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::{Project, StateDir};

    #[test]
    fn a_linked_worktree_resolves_to_the_main_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap().join("app");
        let common = root.join(".git");
        let linked_git = common.join("worktrees").join("wt");
        fs::create_dir_all(&linked_git).unwrap();
        fs::write(linked_git.join("commondir"), "../..\n").unwrap();
        let worktree = root.parent().unwrap().join("wt").join("src");
        fs::create_dir_all(&worktree).unwrap();
        fs::write(
            worktree.parent().unwrap().join(".git"),
            format!("gitdir: {}\n", linked_git.display()),
        )
        .unwrap();

        assert_eq!(Project::root(&worktree), Some(root.clone()));
        assert_eq!(Project::root(&root.join(".git")), Some(root.clone()));
        let project = Project::discover(&worktree).unwrap();
        assert_eq!(project.name, "app");
        assert!(project.id.starts_with("app-") && project.id.len() == "app-".len() + 6);
    }

    #[test]
    fn outside_git_there_is_no_root() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(Project::root(tmp.path()), None);
    }

    #[test]
    fn rexomp_state_wins_then_xdg_then_home() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = fs::canonicalize(tmp.path()).unwrap().join("app");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let id = Project::at(&repo).id;

        let explicit = StateDir::locate(&repo, Some("/s".into()), None, None).unwrap();
        assert_eq!(explicit.path(), PathBuf::from("/s"));
        let xdg = StateDir::locate(&repo, None, Some("/x".into()), Some("/h".into())).unwrap();
        assert_eq!(xdg.path(), PathBuf::from("/x/rexomp").join(&id));
        let home = StateDir::locate(&repo, None, Some("rel".into()), Some("/h".into())).unwrap();
        assert_eq!(
            home.path(),
            PathBuf::from("/h/.local/state/rexomp").join(&id)
        );
    }
}
