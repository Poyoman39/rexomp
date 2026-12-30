//! The title of a subagent, which tells it from the others of its definition.

use rexomp_client::lifecycle::Failure;
use rexomp_tui::text;

const FLAG: &str = "--title";
const GIVEN_WIDTH: usize = 60;
const MADE_WIDTH: usize = 40;
/// A last word that starts before this column is cut rather than left out.
const MIN_WIDTH: usize = 20;

pub struct Title;

impl Title {
    /// The value of `--title` and the task's words. It is read only before them: further on, it
    /// belongs to the task.
    pub fn take(mut words: Vec<String>) -> Result<(Option<String>, Vec<String>), Failure> {
        let Some(first) = words.first() else {
            return Ok((None, words));
        };
        if let Some(title) = first
            .strip_prefix(FLAG)
            .and_then(|rest| rest.strip_prefix('='))
        {
            let title = title.to_owned();
            return Ok((Some(title), words.split_off(1)));
        }
        if first != FLAG {
            return Ok((None, words));
        }
        let task = words.split_off(words.len().min(2));
        match words.pop().filter(|_| !words.is_empty()) {
            Some(title) => Ok((Some(title), task)),
            None => Err(Failure::new(1, "--title needs a title")),
        }
    }

    pub fn of(given: Option<&str>, task: &str) -> String {
        given
            .map(|title| text::cut(&Self::flat(title), GIVEN_WIDTH))
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| Self::made_from(task))
    }

    fn made_from(task: &str) -> String {
        let line = task
            .lines()
            .filter(|line| !line.trim_start().starts_with("```"))
            .map(Self::without_marks)
            .find(|line| line.chars().any(char::is_alphanumeric))
            .unwrap_or_else(|| Self::flat(task));
        Self::shorten(&line)
    }

    fn flat(text: &str) -> String {
        let text = text::clean(text);
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// `line` without its Markdown marks; paths, globs and flags keep theirs.
    fn without_marks(line: &str) -> String {
        let is_mark = |word: &str| word.chars().all(|c| matches!(c, '#' | '-' | '*' | '>'));
        text::clean(line)
            .split_whitespace()
            .skip_while(|word| is_mark(word))
            .map(|word| {
                if word.contains(['`', '/']) || word.starts_with("*.") {
                    word.replace('`', "")
                } else {
                    word.replace('*', "")
                }
            })
            .filter(|word| !word.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn shorten(line: &str) -> String {
        if text::width(line) <= MADE_WIDTH {
            return line.to_owned();
        }
        let cut = text::cut(line, MADE_WIDTH);
        let kept = cut.trim_end_matches('…');
        let is_whole = line[kept.len()..].starts_with(' ');
        let end = kept
            .rfind(' ')
            .filter(|&at| !is_whole && text::width(&kept[..at]) >= MIN_WIDTH)
            .unwrap_or(kept.len());
        format!("{}…", kept[..end].trim_end())
    }
}

#[cfg(test)]
mod tests {
    use rexomp_tui::text::width;

    use super::Title;

    fn take(words: &[&str]) -> (Option<String>, String) {
        let words = words.iter().map(|word| (*word).to_owned()).collect();
        let (title, task) = Title::take(words).unwrap();
        (title, task.join(" "))
    }

    #[test]
    fn the_title_is_read_only_before_the_task() {
        let given = |title: &str, task: &str| (Some(title.to_owned()), task.to_owned());
        assert_eq!(
            take(&["--title", "Fix it", "do", "x"]),
            given("Fix it", "do x")
        );
        assert_eq!(take(&["--title=Fix it", "do x"]), given("Fix it", "do x"));
        assert_eq!(take(&["--title", "Fix it"]), given("Fix it", ""));
        for task in [
            &["add", "--title", "to it"][..],
            &["--title is broken"],
            &["--titles", "x"],
            &[],
        ] {
            assert_eq!(take(task), (None, task.join(" ")));
        }
        assert!(Title::take(vec!["--title".to_owned()]).is_err());
    }

    #[test]
    fn a_given_title_is_one_line_of_60_columns_at_most() {
        assert_eq!(
            Title::of(Some(" Fix \"the\"\n\tparser\u{1b}[31m "), "x"),
            "Fix \"the\" parser"
        );
        assert_eq!(width(&Title::of(Some(&"a".repeat(80)), "x")), 60);
        assert_eq!(Title::of(Some(" \n"), "do x"), "do x");
    }

    #[test]
    fn a_title_is_made_from_the_first_line_with_words() {
        for (task, title) in [
            ("fix it", "fix it"),
            (
                "\n  \n---\n# Fix the `parser`\n\nIt fails.",
                "Fix the parser",
            ),
            ("- **Goal**: read src/**/*.rs", "Goal: read src/**/*.rs"),
            ("* a well-known bug", "a well-known bug"),
            ("```\n```\nRun `cargo test`", "Run cargo test"),
            ("???", "???"),
            (
                "Find why the parser tests fail on Linux and fix them",
                "Find why the parser tests fail on Linux…",
            ),
            (
                "Find why the parser tests fail on Windows",
                "Find why the parser tests fail on…",
            ),
        ] {
            assert_eq!(Title::of(None, task), title, "{task}");
        }
        let long = Title::of(None, &format!("Read {}", "x".repeat(80)));
        assert_eq!((width(&long), long.ends_with("x…")), (40, true));
        let wide = Title::of(None, &"修复解析器".repeat(10));
        assert_eq!((width(&wide), wide.ends_with('…')), (39, true));
    }
}
