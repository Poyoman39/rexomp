//! The embedded launch package (§14.1): written once per version and content hash, then passed to
//! omp with `-e <dir>`, which loads the extension and its sibling commands and skills.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const FILES: &[(&str, &str)] = &[
    (
        "package.json",
        include_str!("../../../../omp-extension/package.json"),
    ),
    (
        "rexomp.ts",
        include_str!("../../../../omp-extension/rexomp.ts"),
    ),
    ("lib.ts", include_str!("../../../../omp-extension/lib.ts")),
    (
        "inbox.ts",
        include_str!("../../../../omp-extension/inbox.ts"),
    ),
    ("ask.yml", include_str!("../../../../omp-extension/ask.yml")),
    ("sub.yml", include_str!("../../../../omp-extension/sub.yml")),
    (
        "only.yml",
        include_str!("../../../../omp-extension/only.yml"),
    ),
    (
        "commands/rx-spawn.md",
        include_str!("../../../../omp-extension/commands/rx-spawn.md"),
    ),
    (
        "commands/rx-wrap.md",
        include_str!("../../../../omp-extension/commands/rx-wrap.md"),
    ),
    (
        "commands/rx-ask.md",
        include_str!("../../../../omp-extension/commands/rx-ask.md"),
    ),
    (
        "commands/rx-respawn.md",
        include_str!("../../../../omp-extension/commands/rx-respawn.md"),
    ),
    (
        "commands/rx-reinit.md",
        include_str!("../../../../omp-extension/commands/rx-reinit.md"),
    ),
    (
        "commands/rx-dashboard.md",
        include_str!("../../../../omp-extension/commands/rx-dashboard.md"),
    ),
    (
        "commands/rx-config.md",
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

pub struct LaunchPackage;

impl LaunchPackage {
    /// `<version>-<hash8>`: a live omp keeps its own copy while a newer binary writes another.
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

    /// The package dir under `root` (`$XDG_DATA_HOME/rexomp/omp`), written only when missing:
    /// files go to a temporary dir renamed into place, so readers never see half a package.
    pub fn ensure(root: &Path) -> io::Result<PathBuf> {
        let dir = root.join(Self::name());
        if dir.is_dir() {
            return Ok(dir);
        }
        fs::create_dir_all(root)?;
        let tmp = root.join(format!(".{}.{}", Self::name(), std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        for (path, content) in FILES {
            let file = tmp.join(path);
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(file, content)?;
        }
        match fs::rename(&tmp, &dir) {
            // Another launch won the race with identical content.
            Err(_) if dir.is_dir() => {
                let _ = fs::remove_dir_all(&tmp);
                Ok(dir)
            }
            other => other.map(|()| dir),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::LaunchPackage;

    #[test]
    fn writes_the_package_once_and_reuses_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = LaunchPackage::ensure(tmp.path()).unwrap();
        assert!(dir.ends_with(LaunchPackage::name()));
        assert!(dir.join("rexomp.ts").is_file());
        assert!(dir.join("commands/rx-spawn.md").is_file());
        std::fs::write(dir.join("marker"), "").unwrap();
        assert_eq!(LaunchPackage::ensure(tmp.path()).unwrap(), dir);
        assert!(dir.join("marker").exists());
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
    }
}
