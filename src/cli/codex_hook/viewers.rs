use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use rexomp_client::pane::PaneFiles;
use rexomp_exec::Detached;
use rexomp_store::paths::StateDir;
use serde_json::Value;

use super::files::SessionFiles;

const STARTED: &str = ".started";
const OPENED: &str = ".opened";
const STOPPED: &str = ".stopped";

/// Opening a pane first clears its done mark, so a mark made meanwhile would be lost. The opener
/// writes `opened` then looks for `stopped`; [`Viewers::stop`] does the reverse: whichever comes
/// last marks the pane done.
const OPEN: &str = r#"opened=$1 stopped=$2 key=$3 bin=$4
shift 4
"$bin" "$@"
: > "$opened"
[ -e "$stopped" ] || exit 0
"$bin" pane done "$key"
rm -f "$opened" "$stopped""#;

/// The panes that show a session's subagents.
pub struct Viewers<'a> {
    pub dir: &'a StateDir,
    pub files: &'a SessionFiles,
}

impl Viewers<'_> {
    fn mark(&self, id: &str, kind: &str) -> PathBuf {
        self.files.path(&format!("{id}{kind}"))
    }

    pub fn start(&self, bin: &Path, id: &str, transcript: &str, kind: &str) {
        if !SessionFiles::is_plain(id) || self.mark(id, STARTED).exists() {
            return;
        }
        for stale in [OPENED, STOPPED] {
            let _ = fs::remove_file(self.mark(id, stale));
        }
        let name = Self::name(Path::new(transcript)).unwrap_or_else(|| kind.to_owned());
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        let opening = self
            .files
            .write(&format!("{id}{STARTED}"), "")
            .and_then(|()| fs::create_dir_all(self.dir.logs()))
            .and_then(|()| {
                Detached::spawn(
                    Path::new("/bin/sh"),
                    self.open_args(bin, id, transcript, &name),
                    &[],
                    &cwd,
                    &self.dir.logs().join("codex-hook.log"),
                )
            });
        if opening.is_err() {
            let _ = fs::remove_file(self.mark(id, STARTED));
        }
    }

    fn open_args(&self, bin: &Path, id: &str, transcript: &str, name: &str) -> Vec<String> {
        let bin = bin.display().to_string();
        let label = format!("Subagent: {name}");
        [
            "-c",
            OPEN,
            "sh",
            &self.mark(id, OPENED).display().to_string(),
            &self.mark(id, STOPPED).display().to_string(),
            id,
            &bin,
            "pane",
            "open",
            "--kind",
            "agent",
            "--label",
            &label,
            "--key",
            id,
            "--",
            &bin,
            "view",
            transcript,
            "--done-key",
            id,
        ]
        .map(str::to_owned)
        .to_vec()
    }

    pub fn stop(&self, id: &str) {
        if !SessionFiles::is_plain(id) || fs::remove_file(self.mark(id, STARTED)).is_err() {
            return;
        }
        let _ = self.files.write(&format!("{id}{STOPPED}"), "");
        if self.mark(id, OPENED).exists() {
            let _ = PaneFiles::mark_done(self.dir, id);
            for mark in [OPENED, STOPPED] {
                let _ = fs::remove_file(self.mark(id, mark));
            }
        }
    }

    pub fn stop_all(&self) {
        self.files
            .names()
            .iter()
            .filter_map(|name| name.strip_suffix(STARTED))
            .for_each(|id| self.stop(id));
    }

    /// The task name the parent gave (`/root/<name>`), else the nickname Codex picked.
    fn name(transcript: &Path) -> Option<String> {
        let mut line = String::new();
        BufReader::new(File::open(transcript).ok()?)
            .read_line(&mut line)
            .ok()?;
        let meta: Value = serde_json::from_str(&line).ok()?;
        let payload = &meta["payload"];
        payload["agent_path"]
            .as_str()
            .and_then(|path| path.rsplit('/').next())
            .or_else(|| payload["agent_nickname"].as_str())
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use rexomp_client::pane::PaneFiles;
    use rexomp_store::paths::StateDir;

    use super::{OPENED, STARTED, STOPPED, SessionFiles, Viewers};

    const ID: &str = "01a2bd82-8ddb-7fd1-babe-5b4216f36abf";

    struct Fixture {
        _tmp: tempfile::TempDir,
        base: PathBuf,
        bin: PathBuf,
        dir: StateDir,
        files: SessionFiles,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().to_path_buf();
        let bin = base.join("rexomp");
        fs::write(&bin, "#!/bin/sh\necho \"$*\" >> \"$0.log\"\n").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        let dir = StateDir::new(base.join("state"));
        let files = SessionFiles::new(&dir, "s1").unwrap();
        files.write(&format!("{ID}{STARTED}"), "").unwrap();
        Fixture {
            _tmp: tmp,
            base,
            bin,
            dir,
            files,
        }
    }

    impl Fixture {
        fn viewers(&self) -> Viewers<'_> {
            Viewers {
                dir: &self.dir,
                files: &self.files,
            }
        }

        fn open(&self) -> String {
            let args = self
                .viewers()
                .open_args(&self.bin, ID, "/r/child.jsonl", "probe");
            assert!(
                Command::new("/bin/sh")
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
            fs::read_to_string(self.base.join("rexomp.log")).unwrap()
        }
    }

    #[test]
    fn a_stop_after_the_open_marks_the_pane_done_at_once() {
        let f = fixture();
        assert_eq!(
            f.open(),
            format!(
                "pane open --kind agent --label Subagent: probe --key {ID} -- {} view /r/child.jsonl --done-key {ID}\n",
                f.bin.display()
            )
        );
        assert!(!PaneFiles::done(&f.dir, ID));
        f.viewers().stop_all();
        assert!(PaneFiles::done(&f.dir, ID));
        assert!(f.files.names().is_empty());
    }

    #[test]
    fn a_stop_during_the_open_leaves_the_done_mark_to_the_opener() {
        let f = fixture();
        f.viewers().stop(ID);
        assert!(!PaneFiles::done(&f.dir, ID));
        assert!(f.files.path(&format!("{ID}{STOPPED}")).exists());
        assert!(f.open().ends_with(&format!("\npane done {ID}\n")));
        assert!(f.files.names().is_empty());
    }

    #[test]
    fn a_subagent_never_shown_is_not_marked_done() {
        let f = fixture();
        f.viewers().stop("other");
        f.viewers().stop("../other");
        assert_eq!(f.files.names(), [format!("{ID}{STARTED}")]);
        assert!(!f.files.path(&format!("other{OPENED}")).exists());
    }

    #[test]
    fn the_pane_is_named_after_the_task_then_the_nickname() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("child.jsonl");
        let name = |meta: &str| {
            fs::write(&file, format!("{meta}\n{{}}\n")).unwrap();
            Viewers::name(&file)
        };
        assert_eq!(
            name(r#"{"type":"session_meta","payload":{"agent_path":"/root/probe","agent_nickname":"Ada"}}"#).as_deref(),
            Some("probe")
        );
        assert_eq!(
            name(r#"{"type":"session_meta","payload":{"agent_nickname":"Ada"}}"#).as_deref(),
            Some("Ada")
        );
        assert_eq!(name(r#"{"type":"session_meta","payload":{}}"#), None);
        assert_eq!(Viewers::name(Path::new("/none")), None);
    }
}
