use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;

use crate::command::run_shell;
use crate::diff::{FileDiff, parse_diff};
use crate::mode::Mode;

#[derive(Debug, PartialEq, Deserialize)]
pub struct Refs {
    pub head: String,
    pub base: String,
}

#[derive(Debug, PartialEq, Deserialize)]
pub struct Link {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Side {
    Left,
    Right,
}

#[derive(Debug, PartialEq, Deserialize)]
pub struct Thread {
    pub id: String,
    pub path: String,
    pub line: Option<u32>,
    pub side: Side,
    pub resolved: bool,
    pub comments: Vec<ThreadComment>,
}

#[derive(Debug, PartialEq, Deserialize)]
pub struct ThreadComment {
    pub author: String,
    pub body: String,
    pub created_at: String,
}

#[derive(Deserialize)]
struct ImagePair {
    path: String,
    old: Option<PathBuf>,
    new: Option<PathBuf>,
}

#[derive(Deserialize)]
struct LoadOutput {
    title: String,
    mode: Mode,
    refs: Refs,
    link: Option<Link>,
    diff: String,
    #[serde(default)]
    threads: Vec<Thread>,
    #[serde(default)]
    images: Vec<ImagePair>,
}

#[derive(Debug, PartialEq)]
pub struct Preview {
    pub old: Option<Arc<Path>>,
    pub new: Option<Arc<Path>>,
}

#[derive(Debug, PartialEq)]
pub struct Review {
    pub title: String,
    pub mode: Mode,
    pub refs: Refs,
    pub link: Option<Link>,
    pub files: Arc<[FileDiff]>,
    pub previews: Vec<Option<Preview>>,
}

pub struct Loaded {
    pub review: Review,
    pub threads: Vec<Thread>,
}

pub fn load_review(command: &str) -> Result<Loaded, String> {
    parse_load_output(&run_shell(command, None)?)
}

fn parse_load_output(text: &str) -> Result<Loaded, String> {
    let output: LoadOutput =
        serde_json::from_str(text).map_err(|error| format!("unexpected load output: {error}"))?;
    let files: Arc<[FileDiff]> = parse_diff(&output.diff).into();
    let previews = files
        .iter()
        .map(|file| {
            output
                .images
                .iter()
                .find(|image| image.path == file.path.as_ref())
                .map(|image| Preview {
                    old: image.old.as_deref().map(Arc::from),
                    new: image.new.as_deref().map(Arc::from),
                })
        })
        .collect();
    Ok(Loaded {
        review: Review {
            title: output.title,
            mode: output.mode,
            refs: output.refs,
            link: output.link,
            files,
            previews,
        },
        threads: output.threads,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_load_output() {
        let text = r##"{
  "title": "#21815 Fix totals",
  "mode": {
    "label": "GitHub · #21815 by oziks",
    "accent": "green",
    "empty_hint": "Click a line to comment. Comments become a GitHub review on #21815.",
    "submit_label": "Submit review",
    "events": ["COMMENT", "REQUEST_CHANGES"]
  },
  "refs": { "head": "fix-totals", "base": "main" },
  "link": { "label": "#21815", "url": "https://github.com/o/r/pull/21815" },
  "diff": "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-old\n+new\ndiff --git a/logo.png b/logo.png\nBinary files a/logo.png and b/logo.png differ\n",
  "threads": [
    {
      "id": "PRRT_1",
      "path": "src/a.rs",
      "line": 1,
      "side": "RIGHT",
      "resolved": false,
      "comments": [
        { "author": "oziks", "body": "Why?", "created_at": "2026-12-03T10:00:00Z" }
      ]
    },
    { "id": "PRRT_2", "path": "src/a.rs", "line": null, "side": "LEFT", "resolved": true, "comments": [] }
  ],
  "images": [
    { "path": "logo.png", "old": "/tmp/old/logo.png", "new": null }
  ]
}"##;
        let loaded = parse_load_output(text);
        let Ok(Loaded { review, threads }) = loaded else {
            panic!("load output did not parse");
        };
        assert_eq!(review.title, "#21815 Fix totals");
        assert_eq!(
            review.mode,
            Mode {
                label: "GitHub · #21815 by oziks".to_string(),
                accent: "green".to_string(),
                empty_hint: "Click a line to comment. Comments become a GitHub review on #21815."
                    .to_string(),
                submit_label: "Submit review".to_string(),
                events: vec!["COMMENT".to_string(), "REQUEST_CHANGES".to_string()],
            }
        );
        assert_eq!(
            review.refs,
            Refs {
                head: "fix-totals".to_string(),
                base: "main".to_string()
            }
        );
        assert_eq!(
            review.link,
            Some(Link {
                label: "#21815".to_string(),
                url: "https://github.com/o/r/pull/21815".to_string()
            })
        );
        let paths: Vec<&str> = review.files.iter().map(|file| file.path.as_ref()).collect();
        assert_eq!(paths, vec!["src/a.rs", "logo.png"]);
        assert_eq!(
            review.previews,
            vec![
                None,
                Some(Preview {
                    old: Some(Arc::from(Path::new("/tmp/old/logo.png"))),
                    new: None,
                }),
            ]
        );
        assert_eq!(
            threads,
            vec![
                Thread {
                    id: "PRRT_1".to_string(),
                    path: "src/a.rs".to_string(),
                    line: Some(1),
                    side: Side::Right,
                    resolved: false,
                    comments: vec![ThreadComment {
                        author: "oziks".to_string(),
                        body: "Why?".to_string(),
                        created_at: "2026-12-03T10:00:00Z".to_string(),
                    }],
                },
                Thread {
                    id: "PRRT_2".to_string(),
                    path: "src/a.rs".to_string(),
                    line: None,
                    side: Side::Left,
                    resolved: true,
                    comments: Vec::new(),
                },
            ]
        );
    }
}
