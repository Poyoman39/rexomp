use gpui::SharedString;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Added,
    Removed,
    Context,
}

#[derive(Debug, PartialEq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: SharedString,
}

#[derive(Debug, PartialEq)]
pub struct Hunk {
    pub header: SharedString,
    pub lines: Vec<DiffLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    Added,
    Modified,
    Deleted,
}

#[derive(Debug, PartialEq)]
pub struct FileDiff {
    pub path: SharedString,
    pub status: FileStatus,
    pub added: usize,
    pub removed: usize,
    pub binary: bool,
    pub hunks: Vec<Hunk>,
}

pub fn parse_diff(text: &str) -> Vec<FileDiff> {
    text.strip_prefix("diff --git ")
        .map(|rest| rest.split("\ndiff --git ").map(parse_file).collect())
        .unwrap_or_default()
}

fn parse_file(chunk: &str) -> FileDiff {
    let (header, hunks) = chunk
        .split_once("\n@@ ")
        .map(|(header, body)| (header, body.split("\n@@ ").map(parse_hunk).collect()))
        .unwrap_or((chunk, Vec::new()));
    let count_kind = |kind: LineKind| -> usize {
        hunks
            .iter()
            .map(|hunk: &Hunk| hunk.lines.iter().filter(|line| line.kind == kind).count())
            .sum()
    };
    FileDiff {
        path: parse_path(header).to_string().into(),
        status: parse_status(header),
        added: count_kind(LineKind::Added),
        removed: count_kind(LineKind::Removed),
        binary: header
            .lines()
            .any(|line| line.starts_with("Binary files ")),
        hunks,
    }
}

fn parse_status(header: &str) -> FileStatus {
    header
        .lines()
        .find_map(|line| {
            if line.starts_with("new file mode") {
                Some(FileStatus::Added)
            } else if line.starts_with("deleted file mode") {
                Some(FileStatus::Deleted)
            } else {
                None
            }
        })
        .unwrap_or(FileStatus::Modified)
}

fn parse_path(header: &str) -> &str {
    let field_of = |prefix: &str| {
        header
            .lines()
            .find_map(|line| line.strip_prefix(prefix))
            .map(|path| path.trim_end_matches('\t'))
    };
    field_of("+++ b/")
        .or_else(|| field_of("rename to "))
        .or_else(|| field_of("--- a/"))
        .or_else(|| {
            header
                .lines()
                .next()
                .and_then(|first| first.rsplit_once(" b/"))
                .map(|(_, path)| path)
        })
        .unwrap_or(header)
}

fn parse_hunk(text: &str) -> Hunk {
    let (range_line, body) = text.split_once('\n').unwrap_or((text, ""));
    let lines = body
        .lines()
        .filter_map(classify_line)
        .scan(parse_starts(range_line), |(old, new), (kind, content)| {
            let line = DiffLine {
                kind,
                old: (kind != LineKind::Added).then_some(*old),
                new: (kind != LineKind::Removed).then_some(*new),
                text: content.replace('\t', "    ").into(),
            };
            *old += u32::from(kind != LineKind::Added);
            *new += u32::from(kind != LineKind::Removed);
            Some(line)
        })
        .collect();
    Hunk {
        header: format!("@@ {range_line}").into(),
        lines,
    }
}

fn classify_line(line: &str) -> Option<(LineKind, &str)> {
    let kind = match line.as_bytes().first()? {
        b'+' => LineKind::Added,
        b'-' => LineKind::Removed,
        b' ' => LineKind::Context,
        _ => return None,
    };
    Some((kind, &line[1..]))
}

fn parse_starts(range_line: &str) -> (u32, u32) {
    let (old_field, rest) = range_line.split_once(' ').unwrap_or((range_line, ""));
    let new_field = rest.split(' ').next().unwrap_or("");
    (parse_start(old_field, '-'), parse_start(new_field, '+'))
}

fn parse_start(field: &str, sign: char) -> u32 {
    field
        .strip_prefix(sign)
        .and_then(|range| range.split(',').next())
        .and_then(|start| start.parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(kind: LineKind, old: Option<u32>, new: Option<u32>, text: &str) -> DiffLine {
        DiffLine {
            kind,
            old,
            new,
            text: text.to_string().into(),
        }
    }

    #[test]
    fn parses_modified_file_with_two_hunks() {
        let text = "diff --git a/src/lib.rs b/src/lib.rs\n\
index 1111111..2222222 100644\n\
--- a/src/lib.rs\n\
+++ b/src/lib.rs\n\
@@ -1,3 +1,3 @@ fn main()\n \
first\n\
-old\n\
+new\n \
third\n\
@@ -10,2 +10,3 @@\n \
ten\n\
+\tadded\n \
eleven\n";
        let files = parse_diff(text);
        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert_eq!(file.path.as_ref(), "src/lib.rs");
        assert_eq!((file.added, file.removed), (2, 1));
        assert_eq!(file.hunks[0].header.as_ref(), "@@ -1,3 +1,3 @@ fn main()");
        assert_eq!(
            file.hunks[0].lines,
            vec![
                line(LineKind::Context, Some(1), Some(1), "first"),
                line(LineKind::Removed, Some(2), None, "old"),
                line(LineKind::Added, None, Some(2), "new"),
                line(LineKind::Context, Some(3), Some(3), "third"),
            ]
        );
        assert_eq!(
            file.hunks[1].lines,
            vec![
                line(LineKind::Context, Some(10), Some(10), "ten"),
                line(LineKind::Added, None, Some(11), "    added"),
                line(LineKind::Context, Some(11), Some(12), "eleven"),
            ]
        );
    }

    #[test]
    fn parses_new_deleted_renamed_and_binary_files() {
        let text = "diff --git a/new.txt b/new.txt\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/new.txt\n\
@@ -0,0 +1,2 @@\n\
+one\n\
+two\n\
\\ No newline at end of file\n\
diff --git a/gone.txt b/gone.txt\n\
deleted file mode 100644\n\
--- a/gone.txt\n\
+++ /dev/null\n\
@@ -1 +0,0 @@\n\
-bye\n\
diff --git a/old name.rs b/new name.rs\n\
similarity index 100%\n\
rename from old name.rs\n\
rename to new name.rs\n\
diff --git a/logo.png b/logo.png\n\
Binary files a/logo.png and b/logo.png differ\n";
        let files = parse_diff(text);
        let summary: Vec<(&str, FileStatus, usize, usize, bool, usize)> = files
            .iter()
            .map(|file| {
                (
                    file.path.as_ref(),
                    file.status,
                    file.added,
                    file.removed,
                    file.binary,
                    file.hunks.len(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("new.txt", FileStatus::Added, 2, 0, false, 1),
                ("gone.txt", FileStatus::Deleted, 0, 1, false, 1),
                ("new name.rs", FileStatus::Modified, 0, 0, false, 0),
                ("logo.png", FileStatus::Modified, 0, 0, true, 0),
            ]
        );
        assert_eq!(
            files[0].hunks[0].lines[1],
            line(LineKind::Added, None, Some(2), "two")
        );
        assert_eq!(
            files[1].hunks[0].lines,
            vec![line(LineKind::Removed, Some(1), None, "bye")]
        );
    }

    #[test]
    fn parses_empty_diff() {
        assert!(parse_diff("").is_empty());
    }
}
