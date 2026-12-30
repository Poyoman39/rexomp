//! Images in a text handed to another agent: its session has none of the sender's attachments,
//! and the temporary folders they come from are cleared while a tab can live for weeks.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use rexomp_client::lifecycle::{Console, Failure};
use rexomp_exec::atomic::Atomic;
use rexomp_store::paths::StateDir;
use sha2::{Digest, Sha256};

/// As clap's usage errors.
const USAGE: u8 = 2;
const FOLDER: &str = "attachments";
const EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];
/// omp's tokens. `$$SEC1$$` and `$$MDL1$$` are not files.
const KINDS: [&str; 4] = ["IMG", "VID", "AUD", "ATT"];
const LABELS: [&str; 4] = ["image", "source", "path", "file"];
const HASH_BYTES: usize = 8;
/// The longest process id, Linux's.
const PID_DIGITS: usize = 7;

pub struct Attachments;

impl Attachments {
    /// `text` as the agent that works from it can read it: its temporary images copied to the
    /// state dir and their paths replaced. Refused when it names an image that agent cannot get.
    pub fn hand_over(dir: &StateDir, text: String) -> Result<String, Failure> {
        Self::check_tokens(&text).map_err(Problem::refusal)?;
        Self::keep_images(dir, &Self::temporary_folders(), text, |missing| {
            Err(missing.refusal())
        })
    }

    /// The same for a report on work done, which often names a screenshot already deleted: that
    /// is only a warning.
    pub fn report(
        dir: &StateDir,
        text: String,
        console: &mut dyn Console,
    ) -> Result<String, Failure> {
        Self::check_tokens(&text).map_err(Problem::refusal)?;
        Self::keep_images(dir, &Self::temporary_folders(), text, |missing| {
            console.warn(&missing.warning());
            Ok(())
        })
    }

    /// The same for a wrap summary, which no image may block.
    pub fn record(dir: &StateDir, text: String, console: &mut dyn Console) -> String {
        if let Err(problem) = Self::check_tokens(&text) {
            console.warn(&problem.warning());
        }
        let kept = Self::keep_images(dir, &Self::temporary_folders(), text.clone(), |missing| {
            console.warn(&missing.warning());
            Ok(())
        });
        kept.unwrap_or_else(|failure| {
            console.warn(&format!("rexomp: warning: {failure}"));
            text
        })
    }

    fn temporary_folders() -> Vec<PathBuf> {
        let home = std::env::home_dir();
        let claude = std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| home.as_ref().map(|home| home.join(".claude")));
        [
            "/tmp",
            "/private/tmp",
            "/var/folders",
            "/private/var/folders",
        ]
        .map(PathBuf::from)
        .into_iter()
        .chain([std::env::temp_dir()])
        .chain(claude.map(|dir| dir.join("image-cache")))
        .chain(home.map(|home| home.join(".gemini/antigravity-cli/brain")))
        .collect()
    }

    fn check_tokens(text: &str) -> Result<(), Problem> {
        let tokens = Self::tokens(text);
        let named: BTreeSet<(&str, &str)> = tokens
            .iter()
            .filter(|token| token.has_path(text))
            .map(Token::key)
            .chain(Self::tagged(text))
            .collect();
        let lost: BTreeSet<&str> = tokens
            .iter()
            .filter(|token| !named.contains(&token.key()))
            .map(|token| &text[token.range.clone()])
            .collect();
        if !lost.is_empty() {
            return Err(Problem {
                fact: format!(
                    "{} stands for a file attached to your own session: the agent that gets this text cannot see it.",
                    Self::list(lost)
                ),
                advice: "Write the absolute path of the file in the place of the token and run the command again. The path is beside the attachment in your conversation: `path=` in its tag, `[Image: source: <path>]`, or the list of uploaded images. A text that only talks about such a token must write it without its `$$` or its brackets.",
            });
        }
        let local: BTreeSet<&str> = text
            .match_indices("local://")
            .filter_map(|(at, _)| {
                let word = text[at..].split(char::is_whitespace).next()?;
                Self::image_ends(word).next().map(|end| &word[..end])
            })
            .collect();
        if local.is_empty() {
            return Ok(());
        }
        Err(Problem {
            fact: format!("{} opens only in your own session.", Self::list(local)),
            advice: "Write the absolute path of the file in its place (`realpath <local:// path>` in your bash tool prints it) and run the command again.",
        })
    }

    fn list<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
        items
            .into_iter()
            .map(|item| format!("`{item}`"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn tokens(text: &str) -> Vec<Token<'_>> {
        let marked = text.match_indices("[Image #").filter_map(|(at, open)| {
            let number = digits(&text[at + open.len()..]);
            let end = at + open.len() + number.len();
            (!number.is_empty() && text[end..].starts_with(']')).then(|| Token {
                kind: "IMG",
                number,
                range: at..end + 1,
            })
        });
        let omp = KINDS.into_iter().flat_map(|kind| {
            text.match_indices(kind).filter_map(move |(at, _)| {
                let after = at + kind.len();
                let number = digits(&text[after..]);
                let end = after + number.len();
                if text[..at].ends_with("$$") && !number.is_empty() && text[end..].starts_with("$$")
                {
                    return Some(Token {
                        kind,
                        number,
                        range: at - 2..end + 2,
                    });
                }
                // Between double quotes, the shell made its process id of each `$$`.
                let before = text[..at].trim_end_matches(|c: char| c.is_ascii_digit());
                let pid = &text[before.len()..at];
                let number = number.strip_suffix(pid)?;
                ((2..=PID_DIGITS).contains(&pid.len()) && !number.is_empty()).then_some(Token {
                    kind,
                    number,
                    range: before.len()..end,
                })
            })
        });
        marked.chain(omp).collect()
    }

    /// The tokens omp's own tags give the path of: `<IMG id=1 size=9x9 path="/a.png"/>`.
    fn tagged(text: &str) -> impl Iterator<Item = (&str, &str)> {
        KINDS.into_iter().flat_map(move |kind| {
            text.match_indices(kind).filter_map(move |(at, _)| {
                let tag = text[at + kind.len()..].split('>').next()?;
                let (_, id) = tag.split_once(" id=")?;
                (text[..at].ends_with('<') && tag.contains(" path=\"/"))
                    .then(|| (kind, digits(id.trim_start_matches('"'))))
            })
        })
    }

    fn keep_images(
        dir: &StateDir,
        temporary: &[PathBuf],
        text: String,
        on_missing: impl FnOnce(Problem) -> Result<(), Failure>,
    ) -> Result<String, Failure> {
        let kept = dir.path().join(FOLDER);
        let mut images = Vec::new();
        let mut missing = BTreeSet::new();
        let mut from = 0;
        while let Some(start) = Self::next_path(&text, from, temporary) {
            let line = text[start..].lines().next().unwrap_or_default();
            let ends: Vec<usize> = Self::image_ends(line).collect();
            // The longest: a name may hold spaces, and even another extension.
            let found = ends
                .iter()
                .rev()
                .find_map(|end| Some((*end, Self::existing(&line[..*end])?)));
            from = start + 1;
            if let Some((end, file)) = found {
                from = start + end;
                if file.parent() != Some(&kept) {
                    images.push((start..from, file));
                }
            } else if let Some(end) = ends
                .into_iter()
                .find(|end| Self::is_whole_path(&text[..start], &line[..*end], &line[*end..]))
            {
                from = start + end;
                missing.insert(&line[..end]);
            }
        }
        if !missing.is_empty() {
            on_missing(Problem {
                fact: format!(
                    "no image at {}: the agent that gets this text cannot open it.",
                    Self::list(missing)
                ),
                advice: "Check the path, copy it exactly, and run the command again. For an image still to be made, name only its folder.",
            })?;
        }
        if images.is_empty() {
            return Ok(text);
        }
        let mut handed = String::with_capacity(text.len());
        let mut done = 0;
        for (range, file) in images {
            let copy = Self::store(dir, &kept, &file)
                .map_err(|error| Failure::new(1, format!("{}: {error}", file.display())))?;
            handed.push_str(&text[done..range.start]);
            handed.push_str(&copy.to_string_lossy());
            done = range.end;
        }
        handed.push_str(&text[done..]);
        Ok(handed)
    }

    /// Where the next path into a temporary folder starts, never inside a longer path.
    fn next_path(text: &str, from: usize, temporary: &[PathBuf]) -> Option<usize> {
        text.match_indices('/')
            .map(|(at, _)| at)
            .skip_while(|at| *at < from)
            .find(|at| {
                Self::starts_path(&text[..*at])
                    && temporary.iter().any(|folder| {
                        folder
                            .to_str()
                            .and_then(|folder| {
                                text[*at..].strip_prefix(folder.trim_end_matches('/'))
                            })
                            .is_some_and(|rest| rest.starts_with('/'))
                    })
            })
    }

    /// Whether a `/` after `before` starts an absolute path.
    fn starts_path(before: &str) -> bool {
        before.ends_with("file://")
            || !before.ends_with(|c: char| c.is_alphanumeric() || "/.~_-}\\".contains(c))
    }

    /// Where a name with an image extension may end in `line`.
    fn image_ends(line: &str) -> impl Iterator<Item = usize> {
        line.match_indices('.').filter_map(|(at, _)| {
            let rest = &line[at + 1..];
            let length = rest
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(rest.len());
            let (extension, after) = rest.split_at(length);
            let goes_on = after.starts_with(|c: char| c.is_alphanumeric() || "_-/".contains(c))
                || after
                    .strip_prefix('.')
                    .is_some_and(|after| after.starts_with(char::is_alphanumeric));
            let image = EXTENSIONS
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known));
            (image && !goes_on).then_some(at + 1 + length)
        })
    }

    /// The file `path` names as written, or as a shell, a URL or a model writes it.
    fn existing(path: &str) -> Option<PathBuf> {
        let is_file = |path: &PathBuf| path.is_file();
        Some(PathBuf::from(path))
            .filter(is_file)
            .or_else(|| {
                path.contains('\\')
                    .then(|| PathBuf::from(unescaped(path)))
                    .filter(is_file)
            })
            .or_else(|| {
                path.contains('%')
                    .then(|| percent_decoded(path).map(PathBuf::from))
                    .flatten()
                    .filter(is_file)
            })
            .or_else(|| Self::with_other_spaces(path))
    }

    /// macOS puts a narrow no-break space in the names of its screenshots; models write a space.
    fn with_other_spaces(path: &str) -> Option<PathBuf> {
        let plain = |name: &str| -> String {
            name.chars()
                .map(|c| if c.is_whitespace() { ' ' } else { c })
                .collect()
        };
        let path = Path::new(path);
        let name = path.file_name()?.to_str()?;
        if !name.contains(char::is_whitespace) {
            return None;
        }
        let name = plain(name);
        fs::read_dir(path.parent()?)
            .ok()?
            .flatten()
            .find(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .is_some_and(|found| plain(found) == name)
            })
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
    }

    /// Whether `path`, which names no file, was meant as one: not a pattern, nor a sentence that
    /// goes from a folder to the name of an image.
    fn is_whole_path(before: &str, path: &str, after: &str) -> bool {
        if path.contains(['*', '?', '<', '>', '{', '}', '[', ']', '$', '|', '…'])
            || path.contains("...")
        {
            return false;
        }
        let quoted = [('"', '"'), ('\'', '\''), ('`', '`'), ('<', '>')]
            .into_iter()
            .any(|(open, close)| before.ends_with(open) && after.starts_with(close));
        let inside = path.contains(['"', '\'', '`']);
        (quoted && !inside) || !path.replace("\\ ", "").contains(char::is_whitespace)
    }

    /// Named after its content: an image given twice is stored once. Like `asks/` and `drafts/`,
    /// these stay with the project's state.
    fn store(dir: &StateDir, kept: &Path, image: &Path) -> io::Result<PathBuf> {
        let bytes = fs::read(image)?;
        let hash: String = Sha256::digest(&bytes)[..HASH_BYTES]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let extension = image
            .extension()
            .map(|extension| extension.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let copy = kept.join(format!("{hash}.{extension}"));
        if copy.is_file() {
            return Ok(copy);
        }
        fs::create_dir_all(kept)?;
        fs::create_dir_all(dir.tmp())?;
        match Atomic::create_new(&dir.tmp(), &copy, &bytes) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
            _ => Ok(copy),
        }
    }
}

struct Problem {
    fact: String,
    advice: &'static str,
}

impl Problem {
    fn refusal(self) -> Failure {
        Failure::new(USAGE, format!("{} {}", self.fact, self.advice))
    }

    fn warning(&self) -> String {
        format!("rexomp: warning: {} Sent as is.", self.fact)
    }
}

struct Token<'a> {
    kind: &'static str,
    number: &'a str,
    range: Range<usize>,
}

impl<'a> Token<'a> {
    fn key(&self) -> (&'a str, &'a str) {
        (self.kind, self.number)
    }

    /// Whether the text gives its path right there: `[Image #1]: /a.png`, `/a.png ([Image #1])`,
    /// `[Image #1] path="/a.png"`. A path in a list or a sentence beside it is another file's.
    fn has_path(&self, text: &str) -> bool {
        let is_file = |path: &str| {
            path.starts_with('/')
                && (self.kind != "IMG" || Attachments::image_ends(path).next().is_some())
        };
        let mut after = &text[self.range.end..];
        loop {
            after = after
                .trim_start_matches(|c: char| c.is_whitespace() || ":=([<>\"'`*-–—→]".contains(c));
            let word = after
                .find(|c: char| !c.is_alphabetic())
                .map_or(after, |end| &after[..end]);
            if !LABELS.iter().any(|label| word.eq_ignore_ascii_case(label)) {
                break;
            }
            after = &after[word.len()..];
        }
        if is_file(after.lines().next().unwrap_or_default()) {
            return true;
        }
        let line = text[..self.range.start]
            .lines()
            .next_back()
            .unwrap_or_default();
        let before = line.trim_end_matches(|c: char| c == ' ' || "(=`\"'*".contains(c));
        line[before.len()..].contains(['(', '='])
            && Attachments::image_ends(before).last() == Some(before.len())
            && before
                .match_indices('/')
                .any(|(at, _)| Attachments::starts_path(&before[..at]))
    }
}

fn digits(text: &str) -> &str {
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    &text[..end]
}

fn unescaped(path: &str) -> String {
    let mut chars = path.chars();
    std::iter::from_fn(|| match chars.next()? {
        '\\' => chars.next(),
        other => Some(other),
    })
    .collect()
}

fn percent_decoded(path: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((first, tail)) = rest.split_first() {
        let hex = (*first == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        bytes.push(hex.unwrap_or(*first));
        rest = if hex.is_some() { &tail[2..] } else { tail };
    }
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use rexomp_client::lifecycle::Console;
    use rexomp_store::paths::StateDir;

    use super::{Attachments, Problem};

    #[derive(Default)]
    struct Warnings(Vec<String>);

    impl Console for Warnings {
        fn out(&mut self, _: &str) {}
        fn warn(&mut self, line: &str) {
            self.0.push(line.to_owned());
        }
    }

    struct Scratch {
        tmp: tempfile::TempDir,
        dir: StateDir,
    }

    impl Scratch {
        fn new() -> Scratch {
            let tmp = tempfile::tempdir().unwrap();
            let dir = StateDir::new(tmp.path().join("state"));
            fs::create_dir(tmp.path().join("cache")).unwrap();
            Scratch { tmp, dir }
        }

        fn image(&self, name: &str, content: &str) -> String {
            let path = self.tmp.path().join(name);
            fs::write(&path, content).unwrap();
            path.display().to_string()
        }

        fn keep(&self, text: &str) -> Result<String, String> {
            let cache = [self.tmp.path().join("cache")];
            Attachments::keep_images(&self.dir, &cache, text.to_owned(), |missing| {
                Err(missing.refusal())
            })
            .map_err(|failure| failure.message)
        }

        fn copies(&self) -> Vec<PathBuf> {
            fs::read_dir(self.dir.path().join("attachments"))
                .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
                .unwrap_or_default()
        }
    }

    #[test]
    fn a_token_without_its_path_is_a_usage_error_that_names_it() {
        for (text, token) in [
            ("what is $$IMG1$$?", "$$IMG1$$"),
            ("watch $$VID12$$", "$$VID12$$"),
            ("hear $$AUD1$$", "$$AUD1$$"),
            ("read $$ATT3$$", "$$ATT3$$"),
            ("as in [Image #2].", "[Image #2]"),
            // What bash makes of "$$IMG1$$".
            ("what is 48213IMG148213?", "48213IMG148213"),
            (
                "[Image #1] and [Image #2] (/repo/b.png)",
                "`[Image #1]` stands",
            ),
            ("[Image #1], /repo/logo.png", "[Image #1]"),
            ("compare /repo/logo.png with [Image #1]", "[Image #1]"),
            ("[Image #1] shows /src/a.rs", "[Image #1]"),
            ("<IMG id=2 path=\"/a.png\"/> $$IMG1$$", "$$IMG1$$"),
        ] {
            let failure = Attachments::check_tokens(text)
                .map_err(Problem::refusal)
                .unwrap_err();
            assert_eq!(failure.code, 2, "{text}");
            assert!(failure.message.contains(token), "{text}: {failure}");
            assert!(failure.message.contains("absolute path"), "{text}");
        }
        let failure = Attachments::check_tokens("see local://pasted-image-1f.png")
            .map_err(Problem::refusal)
            .unwrap_err();
        assert!(failure.message.contains("realpath"), "{failure}");
    }

    #[test]
    fn ordinary_text_and_a_token_with_its_path_pass() {
        for text in [
            "echo $$; kill -9 $$ && echo $$IMG",
            "FOO=$$IMG1 make; a $$ IMG1 $$",
            "$$SEC1$$ and $$x^2$$",
            "IMG1, IMG_2041.HEIC, 20261230IMG20261230, vec![Image #a]",
            "read local://plan.md",
            "[Image #1] path=\"/tmp/a.png\"",
            "<image name=[Image #1] path=\"/tmp/a.png\">",
            "fix [Image #1]\n\n[Image: source: /tmp/a b.png]",
            "[Image #1] (/tmp/a.png), then [Image #1] again",
            "/tmp/a.png ([Image #1])",
            "see `/tmp/a b.png` = $$IMG1$$",
            "<IMG id=1 size=9x9 path=\"/tmp/a.png\"/> $$IMG1$$",
            "<IMG id=\"1\" path=\"/tmp/a.png\"/> $$IMG1$$",
            "$$VID1$$: /tmp/a.mov",
        ] {
            let checked = Attachments::check_tokens(text);
            assert!(checked.is_ok(), "{text}");
        }
    }

    #[test]
    fn a_temporary_image_is_copied_once_and_its_path_replaced() {
        let scratch = Scratch::new();
        let first = scratch.image("cache/a.PNG", "pixels");
        let same = scratch.image("cache/b.png", "pixels");
        let elsewhere = scratch.image("logo.png", "logo");
        let handed = scratch
            .keep(&format!("{first} then {same}, not {elsewhere}."))
            .unwrap();
        let copies = scratch.copies();
        let [copy] = &copies[..] else {
            panic!("{copies:?}")
        };
        assert_eq!(fs::read_to_string(copy).unwrap(), "pixels");
        let copy = copy.display();
        assert_eq!(handed, format!("{copy} then {copy}, not {elsewhere}."));
        assert_eq!(scratch.keep(&handed).unwrap(), handed);
    }

    #[test]
    fn a_name_with_spaces_comes_out_of_its_markdown_and_quotes() {
        let scratch = Scratch::new();
        let path = scratch.image("cache/Shot at 9.41\u{202f}AM (é).png", "x");
        let copy = |text: String| scratch.keep(&text).unwrap();
        let bare = copy(path.clone());
        assert!(Path::new(&bare).is_file());
        for (open, close) in [
            ("see ", ", then go"),
            ("`", "`"),
            ("\"", "\""),
            ("'", "'"),
            ("![the page](<", ">)"),
            ("**", "**"),
            ("[Image: source: ", "]"),
            ("path=\"", "\"/> and docs/b.png"),
            ("file://", ""),
        ] {
            let around = |path: &str| format!("{open}{path}{close}");
            assert_eq!(copy(around(&path)), around(&bare));
        }
        let written = [
            path.replace('\u{202f}', " "),
            path.replace(' ', "\\ ").replace('(', "\\("),
            path.replace(' ', "%20").replace('\u{202f}', "%E2%80%AF"),
        ];
        for path in written {
            assert_eq!(copy(format!("({path})")), format!("({bare})"));
        }
    }

    #[test]
    fn a_missing_temporary_image_is_refused_before_any_copy() {
        let scratch = Scratch::new();
        let there = scratch.image("cache/a.png", "x");
        let cache = scratch.tmp.path().join("cache").display().to_string();
        for gone in [
            format!("{cache}/gone.png"),
            format!("`{cache}/gone away.png`"),
        ] {
            let refused = scratch.keep(&format!("{there} and {gone}")).unwrap_err();
            assert!(refused.contains("gone"), "{refused}");
            assert!(!refused.contains("a.png"), "{refused}");
        }
        assert!(scratch.copies().is_empty());
        for ordinary in [
            format!("{cache}/*.png, {cache}/<name>.png and {cache}/$NAME.png"),
            format!("run {cache}/build.sh and look at docs/a.png"),
            format!("/repo{cache}/gone.png and {cache}/a.png.txt"),
            "/repo/docs/gone.png".to_owned(),
        ] {
            assert_eq!(scratch.keep(&ordinary).unwrap(), ordinary);
        }
    }

    #[test]
    fn a_report_naming_a_deleted_screenshot_goes_out_with_a_warning() {
        let scratch = Scratch::new();
        // Under the real temporary folder, as the public functions look there.
        let gone = scratch.tmp.path().join("cache/gone.png");
        let text = format!("Checked, see {}.", gone.display());
        let mut warnings = Warnings::default();
        let reported = Attachments::report(&scratch.dir, text.clone(), &mut warnings).unwrap();
        let recorded = Attachments::record(&scratch.dir, text.clone(), &mut warnings);
        assert_eq!((&reported, &recorded), (&text, &text));
        assert_eq!(warnings.0.len(), 2);
        assert!(warnings.0.iter().all(|line| line.contains("gone.png")));
        assert!(Attachments::hand_over(&scratch.dir, text).is_err());

        let token = "Shown in $$IMG1$$.".to_owned();
        assert!(Attachments::report(&scratch.dir, token.clone(), &mut warnings).is_err());
        let recorded = Attachments::record(&scratch.dir, token.clone(), &mut warnings);
        assert_eq!(recorded, token);
        assert_eq!(warnings.0.len(), 3);
    }
}
