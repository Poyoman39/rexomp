use std::ops::RangeInclusive;

use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LineKind {
    Context,
    Added,
    Removed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Old,
    New,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub(super) start: u64,
    pub(super) count: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct HunkLine {
    pub(super) kind: LineKind,
    pub(super) text: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Hunk {
    pub(super) header: String,
    pub(super) old: Span,
    pub(super) new: Span,
    pub(super) lines: Vec<HunkLine>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct DiffFile {
    pub(super) path: String,
    pub(super) hunks: Vec<Hunk>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct NumberedLine {
    pub(super) kind: LineKind,
    pub(super) old: u64,
    pub(super) new: u64,
}

enum Located {
    Outside(u64),
    Inside(NumberedLine),
}

#[derive(Default)]
struct Parser {
    files: Vec<DiffFile>,
    old_path: Option<String>,
    old_left: u64,
    new_left: u64,
}

impl Side {
    fn missing_kind(self) -> LineKind {
        match self {
            Side::Old => LineKind::Added,
            Side::New => LineKind::Removed,
        }
    }

    fn other(self) -> Side {
        match self {
            Side::Old => Side::New,
            Side::New => Side::Old,
        }
    }
}

impl Span {
    fn first(self) -> u64 {
        if self.count == 0 {
            self.start + 1
        } else {
            self.start
        }
    }

    fn end(self) -> u64 {
        self.first() + self.count
    }

    fn contains(self, line: u64) -> bool {
        (self.first()..self.end()).contains(&line)
    }

    fn parse(text: &str) -> Option<Span> {
        let (start, count) = text.split_once(',').unwrap_or((text, "1"));
        Some(Span {
            start: start.parse().ok()?,
            count: count.parse().ok()?,
        })
    }
}

impl Hunk {
    fn span(&self, side: Side) -> Span {
        match side {
            Side::Old => self.old,
            Side::New => self.new,
        }
    }

    fn reach(&self) -> RangeInclusive<u64> {
        self.new.start..=self.new.start + self.new.count.max(1)
    }

    fn parse_header(line: &str) -> Option<Hunk> {
        let mut words = line.split_whitespace().skip(1);
        let old = Span::parse(words.next()?.strip_prefix('-')?)?;
        let new = Span::parse(words.next()?.strip_prefix('+')?)?;
        Some(Hunk {
            header: line.to_owned(),
            old,
            new,
            lines: Vec::new(),
        })
    }
}

impl NumberedLine {
    fn at(self, side: Side) -> u64 {
        match side {
            Side::Old => self.old,
            Side::New => self.new,
        }
    }
}

impl Parser {
    fn read(mut self, line: &str) -> Parser {
        if self.old_left > 0 || self.new_left > 0 {
            self.read_hunk_line(line);
        } else if let Some(path) = line.strip_prefix("--- ") {
            self.old_path = to_path(path, "a/");
        } else if let Some(path) = line.strip_prefix("+++ ") {
            let path = to_path(path, "b/").or_else(|| self.old_path.take());
            self.files.extend(path.map(|path| DiffFile {
                path,
                hunks: Vec::new(),
            }));
        } else if line.starts_with("@@ ") {
            let hunk = Hunk::parse_header(line);
            self.old_left = hunk.as_ref().map_or(0, |hunk| hunk.old.count);
            self.new_left = hunk.as_ref().map_or(0, |hunk| hunk.new.count);
            if let (Some(file), Some(hunk)) = (self.files.last_mut(), hunk) {
                file.hunks.push(hunk);
            }
        }
        self
    }

    fn read_hunk_line(&mut self, line: &str) {
        let kind = match line.chars().next() {
            Some('\\') => None,
            Some('+') => Some(LineKind::Added),
            Some('-') => Some(LineKind::Removed),
            _ => Some(LineKind::Context),
        };
        if let Some(kind) = kind {
            self.old_left = self
                .old_left
                .saturating_sub(u64::from(kind != LineKind::Added));
            self.new_left = self
                .new_left
                .saturating_sub(u64::from(kind != LineKind::Removed));
            if let Some(hunk) = self.files.last_mut().and_then(|file| file.hunks.last_mut()) {
                hunk.lines.push(HunkLine {
                    kind,
                    text: line.get(1..).unwrap_or_default().to_owned(),
                });
            }
        }
    }
}

pub(super) fn parse_diff(text: &str) -> Vec<DiffFile> {
    text.lines().fold(Parser::default(), Parser::read).files
}

pub(super) fn find_file<'a>(files: &'a [DiffFile], path: &str) -> &'a [Hunk] {
    files
        .iter()
        .find(|file| file.path == path)
        .map_or(&[], |file| file.hunks.as_slice())
}

pub(super) fn find_change_positions(hunks: &[Hunk]) -> impl Iterator<Item = u64> + '_ {
    hunks.iter().flat_map(|hunk| {
        number_lines(hunk)
            .filter(|line| line.kind != LineKind::Context)
            .map(|line| line.new)
    })
}

pub(super) fn to_new_line(hunks: &[Hunk], line: u64) -> Option<u64> {
    to_line(hunks, line, Side::Old)
}

pub(super) fn to_old_line(hunks: &[Hunk], line: u64) -> Option<u64> {
    to_line(hunks, line, Side::New)
}

pub(super) fn has_local_change(hunk: &Hunk, local: &[Hunk]) -> bool {
    let reach = hunk.reach();
    find_change_positions(local).any(|position| reach.contains(&position))
}

pub(super) fn build_origins(both: &[DiffFile], local: &[DiffFile], pr: &[DiffFile]) -> Vec<Value> {
    both.iter()
        .flat_map(|file| {
            let local = find_file(local, &file.path);
            let pr_positions: Vec<u64> = find_change_positions(find_file(pr, &file.path))
                .map(|position| to_new_point(local, position))
                .collect();
            file.hunks.iter().enumerate().map(move |(index, hunk)| {
                let reach = hunk.reach();
                let from_pr = pr_positions.iter().any(|position| reach.contains(position));
                let origin = match (has_local_change(hunk, local), from_pr) {
                    (true, true) => "Local + PR",
                    (true, false) => "Local",
                    (false, _) => "PR",
                };
                json!({ "path": file.path, "hunk": index, "origin": origin })
            })
        })
        .collect()
}

pub(super) fn remap_threads(threads: &[Value], local: &[DiffFile]) -> Vec<Value> {
    threads
        .iter()
        .map(|thread| {
            let hunks = find_file(local, thread["path"].as_str().unwrap_or_default());
            match thread["line"].as_u64() {
                Some(line) if thread["side"] == "RIGHT" && !hunks.is_empty() => {
                    let mut moved = thread.clone();
                    moved["line"] = to_new_line(hunks, line).into();
                    moved
                }
                _ => thread.clone(),
            }
        })
        .collect()
}

pub(super) fn find_github_line(
    both: &[DiffFile],
    local: &[DiffFile],
    path: &str,
    line: u64,
    side: Side,
) -> Option<u64> {
    let local = find_file(local, path);
    find_file(both, path)
        .iter()
        .find(|hunk| hunk.span(side).contains(line))
        .filter(|hunk| !has_local_change(hunk, local))
        .and_then(|_| match side {
            Side::Old => Some(line),
            Side::New => to_old_line(local, line),
        })
}

fn to_path(text: &str, prefix: &str) -> Option<String> {
    let path = text.trim_end_matches('\t');
    (path != "/dev/null").then(|| path.strip_prefix(prefix).unwrap_or(path).to_owned())
}

pub(super) fn number_lines(hunk: &Hunk) -> impl Iterator<Item = NumberedLine> + '_ {
    hunk.lines
        .iter()
        .scan((hunk.old.first(), hunk.new.first()), |(old, new), line| {
            let numbered = NumberedLine {
                kind: line.kind,
                old: *old,
                new: *new,
            };
            *old += u64::from(line.kind != LineKind::Added);
            *new += u64::from(line.kind != LineKind::Removed);
            Some(numbered)
        })
}

fn locate(hunks: &[Hunk], line: u64, from: Side) -> Located {
    hunks
        .iter()
        .filter(|hunk| hunk.span(from).contains(line))
        .find_map(|hunk| {
            number_lines(hunk)
                .find(|numbered| numbered.kind != from.missing_kind() && numbered.at(from) == line)
        })
        .map_or_else(
            || Located::Outside(shift(hunks, line, from)),
            Located::Inside,
        )
}

fn shift(hunks: &[Hunk], line: u64, from: Side) -> u64 {
    let (from_total, to_total) = hunks
        .iter()
        .filter(|hunk| hunk.span(from).end() <= line)
        .fold((0, 0), |(from_total, to_total), hunk| {
            (
                from_total + hunk.span(from).count,
                to_total + hunk.span(from.other()).count,
            )
        });
    (line + to_total).saturating_sub(from_total)
}

fn to_line(hunks: &[Hunk], line: u64, from: Side) -> Option<u64> {
    match locate(hunks, line, from) {
        Located::Outside(moved) => Some(moved),
        Located::Inside(numbered) => {
            (numbered.kind == LineKind::Context).then(|| numbered.at(from.other()))
        }
    }
}

fn to_new_point(hunks: &[Hunk], line: u64) -> u64 {
    match locate(hunks, line, Side::Old) {
        Located::Outside(moved) => moved,
        Located::Inside(numbered) => numbered.new,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{
        Hunk, LineKind, Span, build_origins, find_file, parse_diff, remap_threads, to_new_line,
        to_old_line,
    };

    const TWO_FILES: &str = "\
diff --git a/src/a.rs b/src/a.rs
index 1..2 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,3 +1,4 @@ fn main
 one
+inserted
 two
 three
@@ -10 +11,0 @@
--- removed with dashes
diff --git a/gone.txt b/gone.txt
deleted file mode 100644
--- a/gone.txt
+++ /dev/null
@@ -1,2 +0,0 @@
-x
-y
\\ No newline at end of file
";

    #[test]
    fn a_diff_parses_into_files_with_indexed_hunks_and_tagged_lines() {
        let files = parse_diff(TWO_FILES);
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        assert_eq!(paths, ["src/a.rs", "gone.txt"]);
        let hunks = find_file(&files, "src/a.rs");
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].old, Span { start: 1, count: 3 });
        assert_eq!(hunks[0].new, Span { start: 1, count: 4 });
        assert_eq!(hunks[0].header, "@@ -1,3 +1,4 @@ fn main");
        assert_eq!(
            to_kinds(&hunks[0]),
            [
                LineKind::Context,
                LineKind::Added,
                LineKind::Context,
                LineKind::Context
            ]
        );
        assert_eq!(hunks[0].lines[1].text, "inserted");
        assert_eq!(
            hunks[1].old,
            Span {
                start: 10,
                count: 1
            }
        );
        assert_eq!(
            hunks[1].new,
            Span {
                start: 11,
                count: 0
            }
        );
        assert_eq!(to_kinds(&hunks[1]), [LineKind::Removed]);
        assert_eq!(
            to_kinds(&find_file(&files, "gone.txt")[0]),
            [LineKind::Removed, LineKind::Removed]
        );
    }

    fn to_kinds(hunk: &Hunk) -> Vec<LineKind> {
        hunk.lines.iter().map(|line| line.kind).collect()
    }

    const LOCAL: &str = "\
--- a/src/a.rs
+++ b/src/a.rs
@@ -2,0 +3,2 @@
+new one
+new two
@@ -10 +12 @@
-old ten
+new ten
";

    #[test]
    fn lines_map_through_local_changes_both_ways() {
        let files = parse_diff(LOCAL);
        let hunks = find_file(&files, "src/a.rs");
        let forward: Vec<Option<u64>> = [1, 2, 3, 9, 10, 11]
            .into_iter()
            .map(|line| to_new_line(hunks, line))
            .collect();
        assert_eq!(
            forward,
            [Some(1), Some(2), Some(5), Some(11), None, Some(13)]
        );
        let backward: Vec<Option<u64>> = [2, 3, 4, 5, 11, 12, 13]
            .into_iter()
            .map(|line| to_old_line(hunks, line))
            .collect();
        assert_eq!(
            backward,
            [Some(2), None, None, Some(3), Some(9), None, Some(11)]
        );
    }

    const ORIGIN_LOCAL: &str = "\
--- a/src/a.rs
+++ b/src/a.rs
@@ -20,0 +21 @@
+local only
@@ -41,0 +43 @@
+local near pr
";

    const ORIGIN_PR: &str = "\
--- a/src/a.rs
+++ b/src/a.rs
@@ -4,0 +5 @@
+pr only
@@ -37,0 +39 @@
+pr near local
@@ -60,0 +63 @@
+pr late
";

    const ORIGIN_BOTH: &str = "\
--- a/src/a.rs
+++ b/src/a.rs
@@ -4,0 +5 @@
+pr only
@@ -19,0 +21 @@
+local only
@@ -37,4 +39,6 @@
 a
+pr near local
 b
 c
+local near pr
 d
@@ -60,0 +65 @@
+pr late
";

    #[test]
    fn both_hunks_are_labelled_by_where_their_changes_come_from() {
        let origins = build_origins(
            &parse_diff(ORIGIN_BOTH),
            &parse_diff(ORIGIN_LOCAL),
            &parse_diff(ORIGIN_PR),
        );
        assert_eq!(
            origins,
            [
                json!({ "path": "src/a.rs", "hunk": 0, "origin": "PR" }),
                json!({ "path": "src/a.rs", "hunk": 1, "origin": "Local" }),
                json!({ "path": "src/a.rs", "hunk": 2, "origin": "Local + PR" }),
                json!({ "path": "src/a.rs", "hunk": 3, "origin": "PR" }),
            ]
        );
    }

    #[test]
    fn both_threads_follow_local_insertions_and_lose_changed_lines() {
        let threads = [
            json!({ "id": "T1", "path": "src/a.rs", "line": 7, "side": "RIGHT" }),
            json!({ "id": "T2", "path": "src/a.rs", "line": 10, "side": "RIGHT" }),
            json!({ "id": "T3", "path": "src/a.rs", "line": 7, "side": "LEFT" }),
            json!({ "id": "T4", "path": "src/b.rs", "line": 7, "side": "RIGHT" }),
            json!({ "id": "T5", "path": "src/a.rs", "line": null, "side": "RIGHT" }),
        ];
        let lines: Vec<Value> = remap_threads(&threads, &parse_diff(LOCAL))
            .into_iter()
            .map(|thread| thread["line"].clone())
            .collect();
        assert_eq!(
            lines,
            [json!(9), json!(null), json!(7), json!(7), json!(null)]
        );
    }
}
