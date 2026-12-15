use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const FILES: &[(&str, &str)] = &[
    (
        ".claude-plugin/plugin.json",
        include_str!("../../../../claude-mod/.claude-plugin/plugin.json"),
    ),
    (
        "hooks/hooks.json",
        include_str!("../../../../claude-mod/hooks/hooks.json"),
    ),
    (
        "hooks/register.ts",
        include_str!("../../../../claude-mod/hooks/register.ts"),
    ),
    (
        "hooks/lib.ts",
        include_str!("../../../../claude-mod/hooks/lib.ts"),
    ),
    (
        "rx-commands/rx-spawn.md",
        include_str!("../../../../omp-extension/commands/rx-spawn.md"),
    ),
    (
        "rx-commands/rx-wrap.md",
        include_str!("../../../../omp-extension/commands/rx-wrap.md"),
    ),
    (
        "rx-commands/rx-ask.md",
        include_str!("../../../../omp-extension/commands/rx-ask.md"),
    ),
    (
        "rx-commands/rx-respawn.md",
        include_str!("../../../../omp-extension/commands/rx-respawn.md"),
    ),
    (
        "rx-commands/rx-reinit.md",
        include_str!("../../../../omp-extension/commands/rx-reinit.md"),
    ),
    (
        "rx-commands/rx-dashboard.md",
        include_str!("../../../../omp-extension/commands/rx-dashboard.md"),
    ),
    (
        "rx-commands/rx-config.md",
        include_str!("../../../../omp-extension/commands/rx-config.md"),
    ),
    (
        "skills/rx-cli/SKILL.md",
        include_str!("../../../../omp-extension/skills/rx-cli/SKILL.md"),
    ),
    (
        "skills/rx-cli/wrap.md",
        include_str!("../../../../omp-extension/skills/rx-cli/wrap.md"),
    ),
    (
        "skills/rx-config/SKILL.md",
        include_str!("../../../../omp-extension/skills/rx-config/SKILL.md"),
    ),
];

pub struct ClaudePackage;

impl ClaudePackage {
    pub fn name() -> String {
        let hash = FILES
            .iter()
            .fold(0xcbf2_9ce4_8422_2325u64, |hash, (path, content)| {
                path.bytes()
                    .chain(content.bytes())
                    .fold(hash, |hash, byte| {
                        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
                    })
            });
        format!("{}-{:08x}", env!("CARGO_PKG_VERSION"), hash >> 32)
    }

    pub fn ensure(root: &Path) -> io::Result<PathBuf> {
        let dir = root.join(Self::name());
        if dir.is_dir() {
            return Ok(dir);
        }
        fs::create_dir_all(root)?;
        let tmp = root.join(format!(".{}.{}", Self::name(), std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        FILES.iter().try_for_each(|(path, content)| {
            let file = tmp.join(path);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(file, content)
        })?;
        match fs::rename(&tmp, &dir) {
            Err(_) if dir.is_dir() => {
                let _ = fs::remove_dir_all(&tmp);
                Ok(dir)
            }
            other => other.map(|()| dir),
        }
    }
}
