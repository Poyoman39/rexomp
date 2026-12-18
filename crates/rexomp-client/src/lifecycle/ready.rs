use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use rexomp_exec::Detached;
use rexomp_exec::atomic::Atomic;
use serde::{Deserialize, Serialize};

use super::init::{Init, InitLock};
use super::{Console, Ctx, Failure};

pub const READY: &str = "_ready";
const INIT_PLUGINS: [&str; 2] = ["scripts", "zed"];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReadyStatus {
    Preparing,
    Ready,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct ReadyMeta {
    pub status: ReadyStatus,
    pub path: PathBuf,
    pub base: String,
    pub commit: String,
}

pub struct ReadyWorktree;

impl ReadyWorktree {
    fn dir(ctx: &Ctx<'_>) -> PathBuf {
        ctx.dir.path().join("ready")
    }

    pub fn meta(ctx: &Ctx<'_>) -> Option<ReadyMeta> {
        fs::read(Self::dir(ctx).join("meta.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
    }

    fn set_meta(ctx: &Ctx<'_>, meta: &ReadyMeta) -> Result<(), Failure> {
        let dir = Self::dir(ctx);
        let failed = |e: io::Error| Failure::new(1, format!("{}: {e}", dir.display()));
        ctx.dir.create()?;
        fs::create_dir_all(&dir).map_err(failed)?;
        let bytes = serde_json::to_vec(meta).map_err(|e| Failure::new(1, e.to_string()))?;
        Atomic::write(&ctx.dir.tmp(), &dir.join("meta.json"), &bytes).map_err(failed)
    }

    fn prepare_lock(ctx: &Ctx<'_>) -> io::Result<Option<fs::File>> {
        let dir = Self::dir(ctx);
        fs::create_dir_all(&dir)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("prepare.lock"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(file)),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(error)) => Err(error),
        }
    }

    fn preparer_live(ctx: &Ctx<'_>) -> bool {
        Self::prepare_lock(ctx).is_ok_and(|lock| lock.is_none())
    }

    fn remove_meta(ctx: &Ctx<'_>) {
        let _ = fs::remove_file(Self::dir(ctx).join("meta.json"));
    }

    fn remove_worktree(ctx: &Ctx<'_>, path: &Path) {
        let _ = fs::remove_dir_all(path);
        let _ = ctx.git.worktree_prune(&ctx.root);
    }

    fn discard(ctx: &Ctx<'_>, path: &Path) {
        Self::remove_worktree(ctx, path);
        Self::remove_meta(ctx);
    }

    pub fn take(ctx: &Ctx<'_>, worktree: &Path, branch: &str, base: &str) -> bool {
        let Some(meta) = Self::meta(ctx).filter(|meta| meta.status == ReadyStatus::Ready) else {
            return false;
        };
        let moved = meta.path.is_dir()
            && ctx
                .git
                .worktree_move(&ctx.root, &meta.path, worktree)
                .is_ok();
        let switched = moved && ctx.git.switch_new(worktree, branch, base).is_ok();
        match (moved, switched) {
            (_, true) => Self::remove_meta(ctx),
            (true, false) => Self::discard(ctx, worktree),
            (false, false) => Self::discard(ctx, &meta.path),
        }
        switched
    }

    pub fn refresh(ctx: &Ctx<'_>, enabled: bool, console: &mut dyn Console) {
        let meta = Self::meta(ctx);
        let live = Self::preparer_live(ctx);
        if !enabled {
            match meta {
                Some(meta) if meta.status == ReadyStatus::Preparing && live => {
                    Self::remove_meta(ctx)
                }
                Some(meta) => Self::discard(ctx, &meta.path),
                None => {}
            }
            return;
        }
        let ready = meta.is_some_and(|meta| meta.status == ReadyStatus::Ready);
        if !ready
            && !live
            && let Err(error) = Self::start(ctx)
        {
            console.warn(&format!(
                "rexomp: could not start preparing the ready worktree: {}",
                error.message
            ));
        }
    }

    fn start(ctx: &Ctx<'_>) -> Result<(), Failure> {
        let dir = Self::dir(ctx);
        let failed = |e: io::Error| Failure::new(1, format!("{}: {e}", dir.display()));
        ctx.dir.create()?;
        fs::create_dir_all(&dir).map_err(failed)?;
        let envs = [("REXOMP_STATE", ctx.dir.path().as_os_str())];
        Detached::spawn(
            &ctx.env.bin,
            ["_ready-prepare"],
            &envs,
            &ctx.root,
            &dir.join("log"),
        )
        .map(drop)
        .map_err(failed)
    }

    pub fn prepare(ctx: &Ctx<'_>, path: &Path) -> Result<(), Failure> {
        let Some(_lock) =
            Self::prepare_lock(ctx).map_err(|e| Failure::new(1, format!("prepare lock: {e}")))?
        else {
            return Ok(());
        };
        match Self::meta(ctx) {
            Some(meta) if meta.status == ReadyStatus::Ready => return Ok(()),
            Some(meta) => Self::discard(ctx, &meta.path),
            None => {}
        }
        let base = ctx.git.default_base(&ctx.root)?;
        let meta = ReadyMeta {
            status: ReadyStatus::Preparing,
            path: path.to_owned(),
            commit: ctx.git.rev(&ctx.root, &base)?.unwrap_or_default(),
            base,
        };
        Self::set_meta(ctx, &meta)?;
        let prepared = Self::run(ctx, &meta);
        let ours = Self::meta(ctx).is_some();
        match prepared {
            Ok(commit) if ours => Self::set_meta(
                ctx,
                &ReadyMeta {
                    status: ReadyStatus::Ready,
                    commit,
                    ..meta
                },
            ),
            Ok(_) => {
                Self::remove_worktree(ctx, path);
                Ok(())
            }
            Err(failure) => {
                Self::remove_worktree(ctx, path);
                if ours {
                    Self::remove_meta(ctx);
                }
                Err(failure)
            }
        }
    }

    fn run(ctx: &Ctx<'_>, meta: &ReadyMeta) -> Result<String, Failure> {
        let _lock = InitLock::exclusive(ctx.dir.path())
            .map_err(|e| Failure::new(1, format!("init lock: {e}")))?;
        if let Some(remote) = meta.base.strip_prefix("origin/") {
            ctx.git.fetch(&ctx.root, remote, true);
        }
        if let Some(parent) = meta.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| Failure::new(1, format!("{}: {e}", parent.display())))?;
        }
        ctx.git
            .worktree_add_detached(&ctx.root, &meta.path, &meta.base)?;
        let worktree = meta.path.display().to_string();
        let placeholder = serde_json::json!({
            "slug": READY,
            "worktree": worktree,
            "branch": "",
            "title": "",
        });
        let (commands, _) = ctx.plugins.init_commands(&placeholder);
        if let Some(external) = commands
            .iter()
            .find(|command| !INIT_PLUGINS.contains(&command.plugin.as_str()))
        {
            return Err(Failure::new(
                1,
                format!(
                    "the {} plugin's init needs a real rexompTab: no ready worktree",
                    external.plugin
                ),
            ));
        }
        let env = Init::env_for(&ctx.root, &worktree, "", ctx.dir.path(), &ctx.project);
        for command in &commands {
            println!("$ {}", command.label);
            let Some((program, args)) = command.argv.split_first() else {
                continue;
            };
            let status = Command::new(program)
                .args(args)
                .envs(env.iter().map(|(key, value)| (key, value)))
                .env("REXOMP_READY", "1")
                .envs(&command.env)
                .current_dir(Init::cwd(&worktree, command))
                .stdin(Stdio::null())
                .status()
                .map_err(|e| Failure::new(1, format!("cannot run {}: {e}", command.label)))?;
            if !status.success() {
                return Err(Failure::new(
                    1,
                    format!("{} failed ({status})", command.label),
                ));
            }
        }
        Ok(ctx.git.rev(&meta.path, "HEAD")?.unwrap_or_default())
    }
}
