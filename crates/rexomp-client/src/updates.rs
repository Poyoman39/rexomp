//! Self-update at launch (§20.3). rexomp's own update files, shared by every project, live in
//! `$XDG_STATE_HOME/rexomp/updates/`; rexomp 0.x's files beside them are never touched.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::PathBuf;

use rexomp_domain::update::{
    LaunchDecision, LaunchInput, SelfUpdate, Skip, Updater, Version, parse_version,
};
use rexomp_exec::atomic::Atomic;

/// The version of this build.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn running() -> Version {
    parse_version(VERSION).unwrap_or(Version::new(0, 0, 0))
}

/// `$XDG_STATE_HOME/rexomp/` (else `~/.local/state/rexomp/`): `updates/` and `icons/` are ours, the
/// rest of the top level belongs to rexomp 0.x or is a project's state dir.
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

    /// The harness icons drawn for the panel of subagents.
    pub fn icons(&self) -> PathBuf {
        self.base.join("icons")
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

    /// When the last launch check started, in ms since the epoch.
    fn checked_at(&self) -> Option<u64> {
        self.read("last-check")?.parse().ok()
    }

    pub fn latest(&self) -> Option<Version> {
        parse_version(&self.read("latest")?)
    }

    pub fn write_latest(&self, version: &Version) -> io::Result<()> {
        self.write("latest", &version.to_string())
    }
}

/// What the launch knows about the person and the settings (no file, no network).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LaunchEnv {
    pub interactive: bool,
    pub auto: bool,
    pub no_update_env: bool,
}

/// What a launch did about updates.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Launched {
    /// The detached check started; the launch did not wait for it.
    Checking,
    Skipped(Skip),
    /// A launch checked less than `AutoUpdate::INTERVAL_MS` ago.
    Recent,
    /// The detached check could not start; the launch goes on.
    NotStarted(String),
    /// Shown once: the install receipt belongs to another copy.
    Warning(String),
}

/// Held by the running background update for its whole run: one at a time.
pub struct UpdateLock {
    file: fs::File,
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
        match file.try_lock() {
            Ok(()) => Ok(Some(UpdateLock { file })),
            Err(fs::TryLockError::WouldBlock) => Ok(None),
            Err(fs::TryLockError::Error(error)) => Err(error),
        }
    }

    /// A background update is running now.
    pub fn held(files: &UpdateFiles) -> bool {
        matches!(Self::acquire(files), Ok(None))
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        // Closing is not enough: a child forked by another thread holds a copy until it execs.
        let _ = self.file.unlock();
    }
}

pub struct AutoUpdate;

impl AutoUpdate {
    pub const INTERVAL_MS: u64 = 24 * 3_600_000;

    /// At an interactive launch: reads the receipt (local), then starts `start`, the detached
    /// `rexomp update --background`, unless one is still running or a launch checked less than a
    /// day before `now` (ms since the epoch). Never waits on the network, never fails the launch.
    pub fn at_launch(
        files: &UpdateFiles,
        updater: &mut dyn Updater,
        env: LaunchEnv,
        now: u64,
        start: &mut dyn FnMut(&UpdateFiles) -> io::Result<()>,
    ) -> Launched {
        let input = LaunchInput {
            interactive: env.interactive,
            auto: env.auto,
            no_update_env: env.no_update_env,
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
            LaunchDecision::Check
                if files
                    .checked_at()
                    .is_some_and(|at| at <= now && now - at < Self::INTERVAL_MS) =>
            {
                Launched::Recent
            }
            LaunchDecision::Check => match start(files) {
                Ok(()) => {
                    let _ = files.write("last-check", &now.to_string());
                    Launched::Checking
                }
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
    };

    fn files() -> (tempfile::TempDir, UpdateFiles) {
        let dir = tempfile::tempdir().unwrap();
        let files = UpdateFiles::at(dir.path().join("rexomp"));
        (dir, files)
    }

    const NOW: u64 = 1_800_000_000_000;

    #[test]
    fn a_launch_starts_a_detached_check_unless_one_runs_and_never_touches_the_network() {
        let (_dir, files) = files();
        let mut updater = ours();
        let mut started = 0;
        let mut start = |_: &UpdateFiles| {
            started += 1;
            Ok(())
        };
        let running = UpdateLock::acquire(&files).unwrap().unwrap();
        assert!(UpdateLock::acquire(&files).unwrap().is_none());
        assert_eq!(
            AutoUpdate::at_launch(&files, &mut updater, ENV, NOW, &mut start),
            Launched::Skipped(Skip::InFlight)
        );
        drop(running);
        assert_eq!(
            AutoUpdate::at_launch(&files, &mut updater, ENV, NOW, &mut start),
            Launched::Checking
        );
        assert_eq!(started, 1);
        assert_eq!(updater.network, 0);
    }

    #[test]
    fn a_dropped_lock_is_free_while_a_copy_of_its_descriptor_is_open() {
        let (_dir, files) = files();
        let running = UpdateLock::acquire(&files).unwrap().unwrap();
        let _inherited = running.file.try_clone().unwrap();
        drop(running);
        assert!(!UpdateLock::held(&files));
    }

    #[test]
    fn launches_check_at_most_once_a_day() {
        let (_dir, files) = files();
        let mut started = 0;
        let mut start = |_: &UpdateFiles| {
            started += 1;
            Ok(())
        };
        let mut launch = |now| AutoUpdate::at_launch(&files, &mut ours(), ENV, now, &mut start);
        assert_eq!(launch(NOW), Launched::Checking);
        assert_eq!(launch(NOW + 1), Launched::Recent);
        assert_eq!(launch(NOW + AutoUpdate::INTERVAL_MS - 1), Launched::Recent);
        assert_eq!(launch(NOW + AutoUpdate::INTERVAL_MS), Launched::Checking);
        // A clock set back does not silence the checks.
        assert_eq!(launch(NOW), Launched::Checking);
        drop(launch);
        assert_eq!(started, 3);
    }

    #[test]
    fn a_failed_start_is_not_counted_as_a_check() {
        let (_dir, files) = files();
        let launched = AutoUpdate::at_launch(&files, &mut ours(), ENV, NOW, &mut |_| {
            Err(io::Error::other("no fork"))
        });
        assert!(matches!(launched, Launched::NotStarted(_)));
        let launched = AutoUpdate::at_launch(&files, &mut ours(), ENV, NOW, &mut |_| Ok(()));
        assert_eq!(launched, Launched::Checking);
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
                AutoUpdate::at_launch(&files, &mut ours(), env, NOW, &mut |_| panic!("started"));
            assert_eq!(launched, Launched::Skipped(Skip::OptedOut));
        }
        let mut missing = FakeUpdater {
            receipt: Receipt::Missing,
            network: 0,
        };
        let launched =
            AutoUpdate::at_launch(&files, &mut missing, ENV, NOW, &mut |_| panic!("started"));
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
        let first = AutoUpdate::at_launch(&files, &mut other, ENV, NOW, &mut start);
        let Launched::Warning(line) = first else {
            panic!("{first:?}")
        };
        assert!(line.contains("/opt/rx"));
        if !running().pre.is_empty() {
            assert!(line.contains(&format!("/download/v{VERSION}/")));
        }
        let second = AutoUpdate::at_launch(&files, &mut other, ENV, NOW, &mut start);
        assert_eq!(second, Launched::Skipped(Skip::AlreadyWarned));
    }
}
