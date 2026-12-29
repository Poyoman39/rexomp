//! The harness icons of the panel of subagents, drawn from the glyphs of the installed Rex.app.
//! Those belong to Rex and to the brands: they are read there, never shipped with rexomp.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use rexomp_client::updates::UpdateFiles;
use rexomp_exec::{Cmd, Runner};

const SCRIPT: &str = include_str!("harness-tiles.js");
/// Raised with each change of [`SCRIPT`] that changes what it draws.
const DRAWING: u32 = 1;
const GLYPHS: &str = "Contents/Resources/SuperBlockIcons_SuperBlockIcons.bundle";
const DEADLINE: Duration = Duration::from_secs(10);

pub(super) struct Tiles {
    /// The Rex.app this pane runs in.
    app: PathBuf,
    /// One folder per version of Rex and of the drawing.
    cache: PathBuf,
    /// What this process got, nothing after a failure: it draws once.
    loaded: OnceLock<HashMap<String, Vec<u8>>>,
}

impl Tiles {
    /// `None` outside a Rex app for macOS, which names itself to its panes.
    pub(super) fn locate() -> Option<Tiles> {
        let app = std::env::var_os("REX_APP").filter(|_| cfg!(target_os = "macos"))?;
        Some(Tiles::new(app.into(), UpdateFiles::from_env()?.icons()))
    }

    fn new(app: PathBuf, cache: PathBuf) -> Tiles {
        Tiles {
            app,
            cache,
            loaded: OnceLock::new(),
        }
    }

    /// The PNG of each harness, by name.
    pub(super) fn load(&self, runner: &dyn Runner) -> &HashMap<String, Vec<u8>> {
        self.loaded
            .get_or_init(|| self.read_or_draw(runner).unwrap_or_default())
    }

    fn read_or_draw(&self, runner: &dyn Runner) -> io::Result<HashMap<String, Vec<u8>>> {
        let plist = fs::read_to_string(self.app.join("Contents/Info.plist"))?;
        let version = Self::version(&plist)
            .ok_or_else(|| io::Error::other("no version in Rex.app's Info.plist"))?;
        let dir = self.cache.join(format!("{version}-{DRAWING}"));
        if !dir.is_dir() {
            self.draw(&dir, runner)?;
        }
        Self::read(&dir)
    }

    /// Draws in a folder of its own that then takes its name whole, so nobody reads half of it.
    fn draw(&self, dir: &Path, runner: &dyn Runner) -> io::Result<()> {
        let glyphs = self.app.join(GLYPHS);
        if !glyphs.is_dir() {
            return Err(io::Error::other("this Rex.app has no glyphs"));
        }
        let name = dir.file_name().unwrap_or_default().to_string_lossy();
        let own = self.cache.join(format!(".{name}.{}", std::process::id()));
        fs::create_dir_all(&own)?;
        let cmd = Cmd::new("/usr/bin/osascript", DEADLINE)
            .args(["-l", "JavaScript", "-e", SCRIPT])
            .arg(&glyphs)
            .arg(&own);
        let drawn = match runner.run(&cmd) {
            Ok(output) if output.success() => fs::rename(&own, dir),
            Ok(output) => Err(io::Error::other(output.stderr)),
            Err(error) => Err(io::Error::other(error.to_string())),
        };
        if drawn.is_err() {
            let _ = fs::remove_dir_all(&own);
            // Another panel may have drawn them meanwhile.
            return if dir.is_dir() { Ok(()) } else { drawn };
        }
        self.forget_others(dir);
        Ok(())
    }

    fn forget_others(&self, dir: &Path) {
        for entry in fs::read_dir(&self.cache).into_iter().flatten().flatten() {
            let is_hidden = entry.file_name().to_string_lossy().starts_with('.');
            if entry.path() != dir && !is_hidden {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }

    fn read(dir: &Path) -> io::Result<HashMap<String, Vec<u8>>> {
        Ok(fs::read_dir(dir)?
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                let name = path.file_stem()?.to_str()?.to_owned();
                (path.extension()? == "png").then_some((name, fs::read(&path).ok()?))
            })
            .collect())
    }

    /// `<version>-<build>` of an XML `Info.plist`, safe as a file name.
    fn version(plist: &str) -> Option<String> {
        let value = |key: &str| {
            let (_, rest) = plist.split_once(&format!("<key>{key}</key>"))?;
            let (value, _) = rest
                .trim_start()
                .strip_prefix("<string>")?
                .split_once("</string>")?;
            let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '.';
            (value.starts_with(|c: char| c.is_ascii_alphanumeric()) && value.chars().all(is_plain))
                .then_some(value)
        };
        Some(format!(
            "{}-{}",
            value("CFBundleShortVersionString")?,
            value("CFBundleVersion")?
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rexomp_exec::{Cmd, ExecError, Output, Runner};
    use tempfile::TempDir;

    use super::{GLYPHS, Tiles};

    /// Stands for `osascript`: writes one tile, or fails.
    struct Drawer {
        runs: AtomicUsize,
        code: i32,
    }

    impl Drawer {
        fn new(code: i32) -> Drawer {
            Drawer {
                runs: AtomicUsize::new(0),
                code,
            }
        }

        fn runs(&self) -> usize {
            self.runs.load(Ordering::Relaxed)
        }
    }

    impl Runner for Drawer {
        fn run(&self, cmd: &Cmd) -> Result<Output, ExecError> {
            self.runs.fetch_add(1, Ordering::Relaxed);
            let out = PathBuf::from(cmd.argv().last().unwrap());
            fs::write(out.join("omp.png"), b"tile").unwrap();
            Ok(Output {
                code: self.code,
                stdout: String::new(),
                stderr: String::new(),
            })
        }
    }

    struct Rex(TempDir);

    impl Rex {
        fn new() -> Rex {
            let rex = Rex(tempfile::tempdir().unwrap());
            fs::create_dir_all(rex.app().join(GLYPHS)).unwrap();
            rex.install("1.0.2");
            rex
        }

        fn app(&self) -> PathBuf {
            self.0.path().join("Rex.app")
        }

        fn install(&self, version: &str) {
            let plist = format!(
                "<dict>\n\t<key>CFBundleShortVersionString</key>\n\t<string>{version}</string>\n\t<key>CFBundleVersion</key>\n\t<string>7</string>\n</dict>"
            );
            fs::write(self.app().join("Contents/Info.plist"), plist).unwrap();
        }

        /// As another panel would.
        fn tiles(&self) -> Tiles {
            Tiles::new(self.app(), self.0.path().join("icons"))
        }

        fn cached(&self) -> Vec<String> {
            fs::read_dir(self.0.path().join("icons"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect()
        }
    }

    #[test]
    fn tiles_are_drawn_once_per_version_of_rex() {
        let rex = Rex::new();
        let drawer = Drawer::new(0);
        for _ in 0..2 {
            assert_eq!(rex.tiles().load(&drawer)["omp"], b"tile");
        }
        assert_eq!(
            (drawer.runs(), rex.cached()),
            (1, vec!["1.0.2-7-1".to_owned()])
        );
        rex.install("1.1.0");
        rex.tiles().load(&drawer);
        assert_eq!(
            (drawer.runs(), rex.cached()),
            (2, vec!["1.1.0-7-1".to_owned()])
        );
    }

    #[test]
    fn a_failure_leaves_nothing_and_is_not_tried_again_by_the_same_panel() {
        let rex = Rex::new();
        let drawer = Drawer::new(1);
        let tiles = rex.tiles();
        assert!(tiles.load(&drawer).is_empty() && tiles.load(&drawer).is_empty());
        assert_eq!(drawer.runs(), 1);
        assert!(rex.cached().is_empty());
    }

    #[test]
    fn without_its_glyphs_or_its_version_nothing_runs() {
        let rex = Rex::new();
        let drawer = Drawer::new(0);
        rex.install("../../x");
        assert!(rex.tiles().load(&drawer).is_empty());
        rex.install("1.0.2");
        fs::remove_dir(rex.app().join(GLYPHS)).unwrap();
        assert!(rex.tiles().load(&drawer).is_empty());
        assert_eq!(drawer.runs(), 0);
    }
}
