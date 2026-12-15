//! Atomic file writes: tmp + fsync, then rename (replace) or link (create-only), then fsync the dir.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub struct Atomic;

impl Atomic {
    /// Replaces `path` with `bytes`; readers see the old or the new file, never a mix.
    pub fn write(tmp_dir: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let tmp = Self::stage(tmp_dir, bytes)?;
        Self::commit(&tmp, path)
    }

    pub fn write_mode(tmp_dir: &Path, path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
        let tmp = Self::stage(tmp_dir, bytes)?;
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
        Self::commit(&tmp, path)
    }

    /// Writes `bytes` to a fresh fsynced file in `tmp_dir`, for [`Self::commit`] or [`Self::link`].
    pub fn stage(tmp_dir: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
        loop {
            let tmp = tmp_dir.join(format!(
                "{}-{:016x}.tmp",
                std::process::id(),
                fastrand::u64(..)
            ));
            let mut file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)
            {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                other => other?,
            };
            file.write_all(bytes)?;
            Self::fsync(&file)?;
            return Ok(tmp);
        }
    }

    pub fn commit(tmp: &Path, path: &Path) -> io::Result<()> {
        fs::rename(tmp, path)?;
        Self::sync_parent(path)
    }

    /// Creates `path` from a staged file; fails with `AlreadyExists` instead of overwriting.
    pub fn link(tmp: &Path, path: &Path) -> io::Result<()> {
        let linked = fs::hard_link(tmp, path);
        let _ = fs::remove_file(tmp);
        linked?;
        Self::sync_parent(path)
    }

    pub fn create_new(tmp_dir: &Path, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let tmp = Self::stage(tmp_dir, bytes)?;
        Self::link(&tmp, path)
    }

    /// Removes staged files left by a crash; younger ones may belong to a live writer.
    pub fn sweep(tmp_dir: &Path, older_than: Duration) -> io::Result<()> {
        let now = SystemTime::now();
        for entry in fs::read_dir(tmp_dir)? {
            let entry = entry?;
            let modified = entry.metadata()?.modified()?;
            if now.duration_since(modified).unwrap_or_default() > older_than {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(())
    }

    fn sync_parent(path: &Path) -> io::Result<()> {
        match path.parent() {
            Some(dir) => Self::fsync(&File::open(dir)?),
            None => Ok(()),
        }
    }

    /// Durability barrier. Unit tests simulate crashes at the steps between barriers, never a
    /// power loss, so they skip the (slow on macOS) flush itself; dependent crates' tests enable
    /// the `test-no-fsync` feature as a dev-dependency.
    pub fn fsync(file: &File) -> io::Result<()> {
        if cfg!(any(test, feature = "test-no-fsync")) {
            Ok(())
        } else {
            file.sync_all()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::ErrorKind;

    use super::Atomic;

    #[test]
    fn create_new_never_overwrites_and_leaves_no_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.json");
        Atomic::create_new(dir.path(), &path, b"one").unwrap();
        let error = Atomic::create_new(dir.path(), &path, b"two").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"one");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn write_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.json");
        Atomic::write(dir.path(), &path, b"one").unwrap();
        Atomic::write(dir.path(), &path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
    }
}
