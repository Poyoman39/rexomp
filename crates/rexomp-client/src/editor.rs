//! The editor (`editor.command`, `editor.name`): run directly, never through a shell, so a shell
//! alias such as `alias code=/Applications/Zed.app/Contents/MacOS/cli` is invisible to it.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use rexomp_exec::Detached;
use serde::Serialize;

/// What the file system says; tests answer from a table.
pub trait Probe {
    fn is_file(&self, path: &Path) -> bool;
    /// Symlinks followed (a `code` on PATH may be Zed's cli).
    fn canonical(&self, path: &Path) -> PathBuf;
}

pub struct RealFs;

impl Probe for RealFs {
    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn canonical(&self, path: &Path) -> PathBuf {
        path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
    }
}

/// Where to look.
pub struct Lookup<'a> {
    /// `editor.command`, empty when unset.
    pub command: &'a str,
    /// `editor.name`, empty when unset.
    pub name: &'a str,
    /// `$PATH`.
    pub path: &'a str,
    pub home: Option<&'a Path>,
    pub macos: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Editor {
    /// The program, resolved to a path, then its arguments.
    pub argv: Vec<String>,
    /// The label: `Zed`, `VS Code`, `Cursor`, or the program's name.
    pub name: String,
    /// The button kind: `vscode` for VS Code, else `editor`.
    pub kind: String,
}

impl Editor {
    pub const FIX: &str = "rexomp config set editor.command <absolute path>";

    /// The editor to run, or why there is none (with the fix).
    pub fn resolve(lookup: &Lookup<'_>, probe: &dyn Probe) -> Result<Editor, String> {
        let mut words = lookup.command.split_whitespace();
        let program = match words.next() {
            Some(program) => Self::find(program, lookup, probe).ok_or_else(|| {
                format!(
                    "editor.command `{program}` is not a program on PATH (shell aliases are not seen): {}",
                    Self::FIX
                )
            })?,
            None => Self::default_program(lookup, probe)
                .ok_or_else(|| format!("no editor found (no zed on PATH, no Zed.app): {}", Self::FIX))?,
        };
        let (name, kind) = Self::label(&probe.canonical(&program), &program, lookup.name);
        let argv = std::iter::once(program.display().to_string())
            .chain(words.map(str::to_owned))
            .collect();
        Ok(Editor { argv, name, kind })
    }

    /// From the config and this process's environment.
    pub fn from_config(config: &rexomp_config::Config) -> Result<Editor, String> {
        let command = config.editor();
        let name = config.editor_name();
        let path = std::env::var("PATH").unwrap_or_default();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        Self::resolve(
            &Lookup {
                command: &command,
                name: &name,
                path: &path,
                home: home.as_deref(),
                macos: cfg!(target_os = "macos"),
            },
            &RealFs,
        )
    }

    pub fn open(&self, path: &Path, cwd: &Path, log: &Path) -> Result<String, String> {
        let (program, args) = self.argv.split_first().ok_or("no editor.command")?;
        let args = args
            .iter()
            .map(OsStr::new)
            .chain(std::iter::once(path.as_os_str()));
        Detached::spawn(Path::new(program), args, &[], cwd, log)
            .map_err(|e| format!("{program}: {e}; fix it with {}", Self::FIX))?;
        Ok(format!("Opened {} in {}", path.display(), self.name))
    }

    fn find(program: &str, lookup: &Lookup<'_>, probe: &dyn Probe) -> Option<PathBuf> {
        let expanded = match (program.strip_prefix("~/"), lookup.home) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => PathBuf::from(program),
        };
        if program.contains('/') {
            return probe.is_file(&expanded).then_some(expanded);
        }
        lookup
            .path
            .split(':')
            .filter(|dir| !dir.is_empty())
            .map(|dir| Path::new(dir).join(program))
            .find(|candidate| probe.is_file(candidate))
    }

    /// `zed` on PATH, else Zed's cli inside the app (macOS).
    fn default_program(lookup: &Lookup<'_>, probe: &dyn Probe) -> Option<PathBuf> {
        if let Some(zed) = Self::find("zed", lookup, probe) {
            return Some(zed);
        }
        if !lookup.macos {
            return None;
        }
        let apps = std::iter::once(PathBuf::from("/Applications"))
            .chain(lookup.home.map(|home| home.join("Applications")));
        apps.flat_map(|dir| {
            ["Zed.app", "Zed Preview.app"].map(|app| dir.join(app).join("Contents/MacOS/cli"))
        })
        .find(|cli| probe.is_file(cli))
    }

    /// The label from where the program really is: never "VS Code" for a `code` that is Zed.
    fn label(resolved: &Path, program: &Path, name: &str) -> (String, String) {
        let text = resolved.display().to_string();
        let file = resolved
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default();
        let detected =
            if text.contains("/Zed.app/") || text.contains("/Zed Preview.app/") || file == "zed" {
                "Zed".to_owned()
            } else if text.contains("/Visual Studio Code.app/") || file == "code" {
                "VS Code".to_owned()
            } else if text.contains("/Cursor.app/") || file == "cursor" {
                "Cursor".to_owned()
            } else {
                let file = program
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let mut chars = file.chars();
                chars
                    .next()
                    .into_iter()
                    .flat_map(char::to_uppercase)
                    .chain(chars)
                    .collect()
            };
        let name = if name.is_empty() {
            detected
        } else {
            name.to_owned()
        };
        let kind = if name == "VS Code" {
            "vscode"
        } else {
            "editor"
        };
        (name, kind.to_owned())
    }
}

#[cfg(test)]
mod tests;
