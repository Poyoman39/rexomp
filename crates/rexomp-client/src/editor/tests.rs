use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{Editor, Lookup, Probe};

/// Files that exist, and the symlinks among them.
struct Fs {
    files: Vec<&'static str>,
    links: BTreeMap<&'static str, &'static str>,
}

impl Probe for Fs {
    fn is_file(&self, path: &Path) -> bool {
        self.files.iter().any(|f| Path::new(f) == path)
    }

    fn canonical(&self, path: &Path) -> PathBuf {
        let text = path.display().to_string();
        PathBuf::from(self.links.get(text.as_str()).copied().unwrap_or(&text))
    }
}

const ZED_CLI: &str = "/Applications/Zed.app/Contents/MacOS/cli";
const VSCODE: &str = "/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code";

fn resolve(command: &str, name: &str, fs: &Fs) -> Result<(Vec<String>, String, String), String> {
    let lookup = Lookup {
        command,
        name,
        path: "/usr/bin:/opt/homebrew/bin",
        home: Some(Path::new("/Users/j")),
        macos: true,
    };
    Editor::resolve(&lookup, fs).map(|e| (e.argv, e.name, e.kind))
}

fn fs(files: &[&'static str], links: &[(&'static str, &'static str)]) -> Fs {
    Fs {
        files: files.to_vec(),
        links: links.iter().copied().collect(),
    }
}

#[test]
fn unset_takes_zed_on_path_else_the_app_cli_else_says_how_to_set_it() {
    let on_path = fs(&["/opt/homebrew/bin/zed", ZED_CLI], &[]);
    assert_eq!(
        resolve("", "", &on_path),
        Ok((
            vec!["/opt/homebrew/bin/zed".to_owned()],
            "Zed".to_owned(),
            "editor".to_owned()
        ))
    );
    // Jonas's Mac: no zed and no code on PATH, only the app.
    let app_only = fs(&[ZED_CLI], &[]);
    assert_eq!(
        resolve("", "", &app_only),
        Ok((
            vec![ZED_CLI.to_owned()],
            "Zed".to_owned(),
            "editor".to_owned()
        ))
    );
    let user_app = fs(
        &["/Users/j/Applications/Zed Preview.app/Contents/MacOS/cli"],
        &[],
    );
    assert_eq!(
        resolve("", "", &user_app).map(|r| r.1),
        Ok("Zed".to_owned())
    );
    let nothing = fs(&[], &[]);
    let error = resolve("", "", &nothing).unwrap_err();
    assert!(
        error.contains("rexomp-next config set editor.command"),
        "{error}"
    );
}

#[test]
fn a_shell_alias_is_not_seen_and_the_error_says_to_use_the_absolute_path() {
    // `alias code=…/Zed.app/…/cli` lives in .zshrc: rexomp runs programs directly.
    let app_only = fs(&[ZED_CLI], &[]);
    let error = resolve("code", "", &app_only).unwrap_err();
    assert!(error.contains("shell aliases are not seen"), "{error}");
    assert_eq!(
        resolve(ZED_CLI, "", &app_only),
        Ok((
            vec![ZED_CLI.to_owned()],
            "Zed".to_owned(),
            "editor".to_owned()
        ))
    );
}

#[test]
fn the_label_follows_where_the_program_really_is() {
    // A `code` on PATH that is Zed's cli is Zed, not VS Code.
    let code_is_zed = fs(&["/usr/bin/code", ZED_CLI], &[("/usr/bin/code", ZED_CLI)]);
    assert_eq!(
        resolve("code --wait", "", &code_is_zed),
        Ok((
            vec!["/usr/bin/code".to_owned(), "--wait".to_owned()],
            "Zed".to_owned(),
            "editor".to_owned()
        ))
    );
    let real_vscode = fs(&["/usr/bin/code", VSCODE], &[("/usr/bin/code", VSCODE)]);
    assert_eq!(
        resolve("code", "", &real_vscode).map(|r| (r.1, r.2)),
        Ok(("VS Code".to_owned(), "vscode".to_owned()))
    );
    let nvim = fs(&["/opt/homebrew/bin/nvim"], &[]);
    assert_eq!(
        resolve("nvim", "", &nvim).map(|r| r.1),
        Ok("Nvim".to_owned())
    );
    // editor.name wins.
    assert_eq!(
        resolve("~/bin/ed", "Cursor", &fs(&["/Users/j/bin/ed"], &[])).map(|r| (r.0, r.1)),
        Ok((vec!["/Users/j/bin/ed".to_owned()], "Cursor".to_owned()))
    );
}
