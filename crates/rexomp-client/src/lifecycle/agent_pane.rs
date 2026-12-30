use std::path::PathBuf;
use std::time::Duration;

use rexomp_domain::ids::OpId;
use rexomp_exec::atomic::Atomic;
use rexomp_exec::{Cmd, Runner, System};

use super::{Ctx, Failure};

pub struct AgentPane;

impl AgentPane {
    const DEADLINE: Duration = Duration::from_secs(5);

    pub fn open(
        ctx: &Ctx<'_>,
        block: &str,
        role: &str,
        label: &str,
        text: &str,
        args: &[String],
    ) -> Result<(), Failure> {
        let file = Self::request(ctx, text)?;
        let argv = [
            ctx.env.bin.display().to_string(),
            "_run-agent".to_owned(),
            role.to_owned(),
            file.display().to_string(),
        ]
        .into_iter()
        .chain(args.iter().cloned());
        let key = file
            .file_stem()
            .map(|id| format!("{role}-{}", id.to_string_lossy()))
            .unwrap_or_default();
        Self::open_pane(ctx, block, "ask", role, &key, label, argv).map(drop)
    }

    pub fn request(ctx: &Ctx<'_>, text: &str) -> Result<PathBuf, Failure> {
        let id = OpId::next(ctx.now(), fastrand::u128(..), None).to_string();
        let file = Self::request_file(ctx, &id);
        file.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .map_err(|e| Failure::new(1, e.to_string()))?;
        Atomic::create_new(&ctx.dir.tmp(), &file, text.as_bytes())
            .map_err(|e| Failure::new(1, e.to_string()))?;
        Ok(file)
    }

    pub fn request_file(ctx: &Ctx<'_>, id: &str) -> PathBuf {
        ctx.dir.path().join("asks").join(format!("{id}.md"))
    }

    pub fn open_pane(
        ctx: &Ctx<'_>,
        block: &str,
        kind: &str,
        name: &str,
        key: &str,
        label: &str,
        argv: impl IntoIterator<Item = String>,
    ) -> Result<String, Failure> {
        let bin = ctx.env.bin.display().to_string();
        let args = [
            "pane", "open", "--kind", kind, "--label", label, "--key", key, "--", "env",
        ]
        .into_iter()
        .map(str::to_owned)
        .chain(
            ctx.env
                .forward
                .iter()
                .map(|(key, value)| format!("{key}={value}")),
        )
        .chain([
            format!("REXOMP_STATE={}", ctx.dir.path().display()),
            format!("REXOMP_ROOT_PATH={}", ctx.root.display()),
            format!("REXOMP_MASTER_BLOCK={block}"),
        ])
        .chain(argv);
        let cmd = Cmd::new(&bin, Self::DEADLINE)
            .args(args)
            .env("REXOMP_ANCHOR_BLOCK", block);
        let output = System
            .run(&cmd)
            .map_err(|e| Failure::new(1, e.to_string()))?;
        if output.success() {
            Ok(output.stdout.trim().to_owned())
        } else {
            Err(Failure::new(
                1,
                format!("could not open the {name} pane: {}", output.stderr.trim()),
            ))
        }
    }
}
