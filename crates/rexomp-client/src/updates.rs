//! Self-update at launch (§20.3). rexomp's own update files, shared by every project, live in
//! `$XDG_STATE_HOME/rexomp/updates/`; rexomp 0.x's files beside them are never touched.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::fd::AsRawFd;
use std::path::PathBuf;

use rexomp_domain::update::{LaunchDecision, LaunchInput, SelfUpdate, Skip, Updater, Version};
use rexomp_store::atomic::Atomic;

/// The version of this build.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn running() -> Version {
    Version::parse(VERSION).unwrap_or(Version::release(0, 0, 0))
}

/// `$XDG_STATE_HOME/rexomp/` (else `~/.local/state/rexomp/`): `updates/` is ours, the rest of the
/// top level belongs to rexomp 0.x or is a project's state dir.
#[derive(Clone, Debug)]
pub struct UpdateFiles {
    base: PathBuf,
}

impl UpdateFiles {
    pub fn at(base: impl Into<PathBuf>) -> UpdateFiles {
        UpdateFiles { base: base.into() }
    }

    pub fn locate(xdg_state_home: Option<OsString>, home: Option<PathBuf>) -> Option<UpdateFiles> {
        let base = xdg_state_home
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home.map(|home| home.join(".local").join("state")))?;
        Some(Self::at(base.join("rexomp")))
    }

    pub fn from_env() -> Option<UpdateFiles> {
        Self::locate(std::env::var_os("XDG_STATE_HOME"), std::env::home_dir())
    }

    pub fn dir(&self) -> PathBuf {
        self.base.join("updates")
    }

    /// The background update's output.
    pub fn log(&self) -> PathBuf {
        self.dir().join("update.log")
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.dir().join(name))
            .ok()
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
    }

    fn write(&self, name: &str, text: &str) -> io::Result<()> {
        let dir = self.dir();
        fs::create_dir_all(&dir)?;
        Atomic::write(&dir, &dir.join(name), text.as_bytes())
    }

    fn lock_path(&self) -> PathBuf {
        self.dir().join("update.lock")
    }

    fn warned(&self) -> Option<String> {
        self.read("receipt-warned")
    }
}

/// What the launch knows about the person and the settings (no file, no network).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LaunchEnv {
    pub interactive: bool,
    pub auto: bool,
    pub no_update_env: bool,
    pub just_updated: bool,
}

/// What a launch did about updates.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Launched {
    /// The detached check started; the launch did not wait for it.
    Checking,
    Skipped(Skip),
    /// The detached check could not start; the launch goes on.
    NotStarted(String),
    /// Shown once: the install receipt belongs to another copy.
    Warning(String),
}

/// Held by the running background update for its whole run: one at a time.
pub struct UpdateLock {
    _file: fs::File,
}

impl UpdateLock {
    /// `None` when another update holds it.
    pub fn acquire(files: &UpdateFiles) -> io::Result<Option<UpdateLock>> {
        fs::create_dir_all(files.dir())?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(files.lock_path())?;
        // SAFETY: flock on a descriptor we own; it is released when the file closes.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(Some(UpdateLock { _file: file }));
        }
        match io::Error::last_os_error() {
            error if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            error => Err(error),
        }
    }

    /// A background update is running now.
    pub fn held(files: &UpdateFiles) -> bool {
        matches!(Self::acquire(files), Ok(None))
    }
}

pub struct AutoUpdate;

impl AutoUpdate {
    /// At every interactive launch: reads the receipt (local), then starts `start`, the detached
    /// `rexomp update --background`, unless one is still running. Never waits on the network, never fails the launch.
    pub fn at_launch(
        files: &UpdateFiles,
        updater: &mut dyn Updater,
        env: LaunchEnv,
        start: &mut dyn FnMut(&UpdateFiles) -> io::Result<()>,
    ) -> Launched {
        let input = LaunchInput {
            interactive: env.interactive,
            auto: env.auto,
            no_update_env: env.no_update_env,
            just_updated: env.just_updated,
            in_flight: UpdateLock::held(files),
            receipt: updater.receipt(),
            warned: files.warned(),
        };
        match SelfUpdate::at_launch(&input) {
            LaunchDecision::Skip(skip) => Launched::Skipped(skip),
            LaunchDecision::Warn { prefix } => {
                let _ = files.write("receipt-warned", &prefix);
                Launched::Warning(format!(
                    "rexomp: not updating itself: the install receipt points to {prefix}, not this binary. Reinstall to fix it: {}",
                    SelfUpdate::install_line(&running())
                ))
            }
            LaunchDecision::Check => match start(files) {
                Ok(()) => Launched::Checking,
                Err(error) => Launched::NotStarted(error.to_string()),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use rexomp_domain::ports::PortResult;
    use rexomp_domain::update::{Channel, Receipt};

    use super::*;

    struct FakeUpdater {
        receipt: Receipt,
        network: u32,
    }

    impl Updater for FakeUpdater {
        fn receipt(&mut self) -> Receipt {
            self.receipt.clone()
        }
        fn latest(&mut self, _: Channel) -> PortResult<Option<Version>> {
            self.network += 1;
            Ok(None)
        }
        fn install(&mut self, _: &Version) -> PortResult<()> {
            self.network += 1;
            Ok(())
        }
    }

    fn ours() -> FakeUpdater {
        FakeUpdater {
            receipt: Receipt::Ours,
            network: 0,
        }
    }

    const ENV: LaunchEnv = LaunchEnv {
        interactive: true,
        auto: true,
        no_update_env: false,
        just_updated: false,
    };

    fn files() -> (tempfile::TempDir, UpdateFiles) {
        let dir = tempfile::tempdir().unwrap();
        let files = UpdateFiles::at(dir.path().join("rexomp"));
        (dir, files)
    }

    #[test]
    fn every_launch_starts_a_detached_check_unless_one_runs_and_never_touches_the_network() {
        let (_dir, files) = files();
        let mut updater = ours();
        let mut started = 0;
        let mut start = |_: &UpdateFiles| {
            started += 1;
            Ok(())
        };
        assert_eq!(
            AutoUpdate::at_launch(&files, &mut updater, ENV, &mut start),
            Launched::Checking
        );
        // Every launch checks, except while a background update still runs.
        let running = UpdateLock::acquire(&files).unwrap().unwrap();
        assert!(UpdateLock::acquire(&files).unwrap().is_none());
        assert_eq!(
            AutoUpdate::at_launch(&files, &mut updater, ENV, &mut start),
            Launched::Skipped(Skip::InFlight)
        );
        drop(running);
        assert_eq!(
            AutoUpdate::at_launch(&files, &mut updater, ENV, &mut start),
            Launched::Checking
        );
        assert_eq!(started, 2);
        assert_eq!(updater.network, 0);
    }

    #[test]
    fn a_failed_start_does_not_fail_the_launch() {
        let (_dir, files) = files();
        let launched = AutoUpdate::at_launch(&files, &mut ours(), ENV, &mut |_| {
            Err(io::Error::other("no fork"))
        });
        assert!(matches!(launched, Launched::NotStarted(_)));
    }

    #[test]
    fn opted_out_or_without_a_receipt_nothing_starts() {
        let (_dir, files) = files();
        let envs = [
            LaunchEnv { auto: false, ..ENV },
            LaunchEnv {
                no_update_env: true,
                ..ENV
            },
        ];
        for env in envs {
            let launched =
                AutoUpdate::at_launch(&files, &mut ours(), env, &mut |_| panic!("started"));
            assert_eq!(launched, Launched::Skipped(Skip::OptedOut));
        }
        let mut missing = FakeUpdater {
            receipt: Receipt::Missing,
            network: 0,
        };
        let launched = AutoUpdate::at_launch(&files, &mut missing, ENV, &mut |_| panic!("started"));
        assert_eq!(launched, Launched::Skipped(Skip::NoReceipt));
    }

    #[test]
    fn another_copys_receipt_warns_once_with_the_tag_installer() {
        let (_dir, files) = files();
        let mut other = FakeUpdater {
            receipt: Receipt::Other {
                prefix: "/opt/rx".to_owned(),
            },
            network: 0,
        };
        let mut start = |_: &UpdateFiles| -> io::Result<()> { panic!("started") };
        let first = AutoUpdate::at_launch(&files, &mut other, ENV, &mut start);
        let Launched::Warning(line) = first else {
            panic!("{first:?}")
        };
        assert!(line.contains("/opt/rx"));
        if running().is_prerelease() {
            assert!(line.contains(&format!("/download/v{VERSION}/")));
        }
        let second = AutoUpdate::at_launch(&files, &mut other, ENV, &mut start);
        assert_eq!(second, Launched::Skipped(Skip::AlreadyWarned));
    }
}
