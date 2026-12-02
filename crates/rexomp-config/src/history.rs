//! Files rexomp writes for the user (config, project scripts): every write keeps the previous
//! version beside it in `.history/<file name>/`, so any change can be listed and undone.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Versions kept per file.
const KEEP: usize = 50;
/// The marker of "the file did not exist before this write".
const ABSENT: &str = "absent";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// Unix milliseconds of the write that replaced it.
    pub at: u64,
    pub path: PathBuf,
    /// The file did not exist before that write.
    pub absent: bool,
}

pub struct Versioned {
    file: PathBuf,
}

impl Versioned {
    pub fn new(file: impl Into<PathBuf>) -> Versioned {
        Versioned { file: file.into() }
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    fn dir(&self) -> PathBuf {
        let name = self
            .file
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_default();
        self.file
            .parent()
            .unwrap_or(Path::new("."))
            .join(".history")
            .join(name)
    }

    pub fn read(&self) -> io::Result<Option<String>> {
        match fs::read_to_string(&self.file) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Replaces the file atomically after saving its current version; `executable` sets +x.
    pub fn write(&self, text: &str, executable: bool) -> io::Result<()> {
        self.snapshot()?;
        self.replace(text, executable)
    }

    pub(crate) fn replace(&self, text: &str, executable: bool) -> io::Result<()> {
        let parent = self.file.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let tmp = parent.join(format!(".{}.tmp", std::process::id()));
        fs::write(&tmp, text)?;
        let mode = if executable { 0o755 } else { 0o644 };
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
        fs::rename(&tmp, &self.file)
    }

    /// Removes the file after saving its current version; a missing file is not an error.
    pub fn remove(&self) -> io::Result<bool> {
        if !self.file.exists() {
            return Ok(false);
        }
        self.snapshot()?;
        fs::remove_file(&self.file)?;
        Ok(true)
    }

    fn snapshot(&self) -> io::Result<()> {
        let dir = self.dir();
        fs::create_dir_all(&dir)?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        // A later name than every existing version, even within the same millisecond.
        let at = self
            .history()?
            .first()
            .map_or(now, |last| now.max(last.at + 1));
        match fs::read(&self.file) {
            Ok(bytes) => fs::write(dir.join(at.to_string()), bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::write(dir.join(format!("{at}.{ABSENT}")), "")?;
            }
            Err(error) => return Err(error),
        }
        for old in self.history()?.into_iter().skip(KEEP) {
            fs::remove_file(old.path)?;
        }
        Ok(())
    }

    /// Previous versions, newest first.
    pub fn history(&self) -> io::Result<Vec<Version>> {
        let entries = match fs::read_dir(self.dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut versions: Vec<Version> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let (at, absent) = match name.strip_suffix(&format!(".{ABSENT}")) {
                    Some(at) => (at.parse().ok()?, true),
                    None => (name.parse().ok()?, false),
                };
                Some(Version {
                    at,
                    path: entry.path(),
                    absent,
                })
            })
            .collect();
        versions.sort_by_key(|v| std::cmp::Reverse(v.at));
        Ok(versions)
    }

    /// Restores the newest previous version and drops it from the history; `None` if there is none.
    pub fn undo(&self) -> io::Result<Option<Version>> {
        let Some(last) = self.history()?.into_iter().next() else {
            return Ok(None);
        };
        if last.absent {
            match fs::remove_file(&self.file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        } else {
            let executable =
                fs::metadata(&self.file).is_ok_and(|m| m.permissions().mode() & 0o111 != 0);
            let parent = self.file.parent().unwrap_or(Path::new("."));
            let tmp = parent.join(format!(".{}.tmp", std::process::id()));
            fs::copy(&last.path, &tmp)?;
            if executable || self.file.extension().is_some_and(|ext| ext == "sh") {
                fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))?;
            }
            fs::rename(&tmp, &self.file)?;
        }
        fs::remove_file(&last.path)?;
        Ok(Some(last))
    }
}

#[cfg(test)]
mod tests {
    use super::Versioned;

    #[test]
    fn every_write_can_be_undone_back_to_no_file() {
        let tmp = tempfile::tempdir().unwrap();
        let file = Versioned::new(tmp.path().join("init.sh"));
        file.write("one", true).unwrap();
        file.write("two", true).unwrap();
        assert!(file.remove().unwrap());
        assert_eq!(file.history().unwrap().len(), 3);
        assert!(file.undo().unwrap().is_some());
        assert_eq!(file.read().unwrap().as_deref(), Some("two"));
        file.undo().unwrap();
        assert_eq!(file.read().unwrap().as_deref(), Some("one"));
        file.undo().unwrap();
        assert_eq!(file.read().unwrap(), None);
        assert!(file.undo().unwrap().is_none());
    }
}
