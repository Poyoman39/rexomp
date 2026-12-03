use serde_json::{Value, json};

use crate::diff::{DiffLine, LineKind};

pub struct DraftComment<'a> {
    pub path: &'a str,
    pub line: &'a DiffLine,
    pub body: &'a str,
}

pub struct DraftReply<'a> {
    pub thread: &'a str,
    pub body: &'a str,
}

pub fn build_submission<'a>(
    event: Option<&str>,
    comments: impl IntoIterator<Item = DraftComment<'a>>,
    replies: impl IntoIterator<Item = DraftReply<'a>>,
) -> Value {
    json!({
        "event": event,
        "comments": comments.into_iter().map(build_comment).collect::<Vec<Value>>(),
        "replies": replies
            .into_iter()
            .map(|reply| json!({ "thread": reply.thread, "body": reply.body }))
            .collect::<Vec<Value>>(),
    })
}

fn build_comment(comment: DraftComment) -> Value {
    let (side, line) = match comment.line.kind {
        LineKind::Removed => ("LEFT", comment.line.old),
        LineKind::Added | LineKind::Context => ("RIGHT", comment.line.new),
    };
    json!({
        "path": comment.path,
        "line": line,
        "side": side,
        "quote": comment.line.text,
        "body": comment.body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_sided_comments_and_replies() {
        let added = DiffLine {
            kind: LineKind::Added,
            old: None,
            new: Some(12),
            text: "    let x = 1;".into(),
        };
        let removed = DiffLine {
            kind: LineKind::Removed,
            old: Some(40),
            new: None,
            text: "fn legacy() {}".into(),
        };
        let submission = build_submission(
            Some("REQUEST_CHANGES"),
            [
                DraftComment {
                    path: "src/a.rs",
                    line: &added,
                    body: "use a\nconst",
                },
                DraftComment {
                    path: "src/b.rs",
                    line: &removed,
                    body: "Keep it",
                },
            ],
            [DraftReply {
                thread: "PRRT_xxx",
                body: "Fixed in abc123",
            }],
        );
        assert_eq!(
            submission,
            json!({
                "event": "REQUEST_CHANGES",
                "comments": [
                    { "path": "src/a.rs", "line": 12, "side": "RIGHT", "quote": "    let x = 1;", "body": "use a\nconst" },
                    { "path": "src/b.rs", "line": 40, "side": "LEFT", "quote": "fn legacy() {}", "body": "Keep it" },
                ],
                "replies": [
                    { "thread": "PRRT_xxx", "body": "Fixed in abc123" },
                ],
            })
        );
    }
}
