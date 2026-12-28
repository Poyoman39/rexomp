//! `rexomp view` (§15.4, Spec §5.3): a plain streaming renderer of a subagent's transcript, so
//! the pane's scrollback works.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde_json::Value;

const BLUE: &str = "\x1b[34m";
const DIM: &str = "\x1b[2m";
const RED: &str = "\x1b[31m";
const BOLD: &str = "\x1b[1m";
const RESET: &str = "\x1b[0m";

/// A file only ever appended to, read from where the last read stopped: opened once it exists
/// and kept open, read only when it grew.
pub struct Tail {
    path: PathBuf,
    file: Option<File>,
    offset: u64,
}

impl Tail {
    pub fn new(path: &Path) -> Tail {
        Tail {
            path: path.to_owned(),
            file: None,
            offset: 0,
        }
    }

    /// Appends what was added since the last read to `buf`.
    pub fn read(&mut self, buf: &mut Vec<u8>) -> io::Result<()> {
        if self.file.is_none() {
            self.file = File::open(&self.path).ok();
        }
        let Some(file) = &mut self.file else {
            return Ok(());
        };
        if file.metadata()?.len() > self.offset {
            self.offset += file.read_to_end(buf)? as u64;
        }
        Ok(())
    }
}

pub struct View;

impl View {
    const POLL: Duration = Duration::from_millis(500);
    const USER_LINES: usize = 12;
    const TOOL_CHARS: usize = 140;
    const ERROR_CHARS: usize = 200;
    pub const DONE: &str = "── done ── closing in 15 s";

    /// The lines one omp or Claude Code transcript entry shows; nothing for entries that are not
    /// messages.
    pub fn render(line: &str) -> Vec<String> {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        let message = &entry["message"];
        match entry["type"].as_str() {
            Some("message") => Self::omp(message),
            Some("user") if entry["isMeta"] != true => Self::claude_user(&message["content"]),
            Some("assistant") => Self::claude_assistant(&message["content"]),
            _ => Vec::new(),
        }
    }

    fn omp(message: &Value) -> Vec<String> {
        let mut out = Vec::new();
        match message["role"].as_str() {
            Some("user") => out.extend(Self::user(&Self::text(&message["content"]))),
            Some("assistant") => {
                for part in message["content"].as_array().into_iter().flatten() {
                    match part["type"].as_str() {
                        Some("text") => {
                            let text = Self::clean(part["text"].as_str().unwrap_or_default());
                            out.extend(text.lines().map(str::to_owned));
                        }
                        Some("toolCall") => {
                            out.push(Self::tool(&part["name"], Self::intent(part)));
                        }
                        _ => {}
                    }
                }
                if message["stopReason"] == "error" {
                    let error = message["errorMessage"].as_str().unwrap_or("error");
                    out.push(Self::error(error));
                }
            }
            Some("toolResult") if message["isError"] == true => {
                out.push(Self::error(&Self::text(&message["content"])));
            }
            _ => {}
        }
        out
    }

    fn claude_user(content: &Value) -> Vec<String> {
        let mut out: Vec<String> = content
            .as_array()
            .into_iter()
            .flatten()
            .filter(|block| block["type"] == "tool_result" && block["is_error"] == true)
            .map(|block| Self::error(&Self::text(&block["content"])))
            .collect();
        let text = Self::text(content);
        if !text.trim().is_empty() {
            out.extend(Self::user(&text));
        }
        out
    }

    fn claude_assistant(content: &Value) -> Vec<String> {
        let mut out = Vec::new();
        for block in content.as_array().into_iter().flatten() {
            match block["type"].as_str() {
                Some("text") => {
                    let text = Self::clean(block["text"].as_str().unwrap_or_default());
                    out.extend(text.lines().map(str::to_owned));
                }
                Some("tool_use") => {
                    let intent = Self::claude_intent(&block["input"]);
                    out.push(Self::tool(&block["name"], intent));
                }
                _ => {}
            }
        }
        out
    }

    fn user(text: &str) -> impl Iterator<Item = String> {
        std::iter::once(format!("{BLUE}▶ user{RESET}"))
            .chain(text.lines().take(Self::USER_LINES).map(str::to_owned))
    }

    fn tool(name: &Value, intent: &str) -> String {
        let name = Self::clean(name.as_str().unwrap_or("tool"));
        let intent = Self::clean(intent).replace('\n', " ");
        let line = format!("⚙ {name}  {intent}");
        format!("{DIM}{}{RESET}", Self::cut(&line, Self::TOOL_CHARS))
    }

    /// Follows `transcript` (waiting for it to exist) until `done`, then prints the rest and
    /// the closing line.
    pub fn follow(
        transcript: &Path,
        done: &dyn Fn() -> bool,
        out: &mut dyn Write,
    ) -> io::Result<()> {
        let name = transcript
            .file_name()
            .map(|name| Self::clean(&name.to_string_lossy()))
            .unwrap_or_default();
        writeln!(out, "{BOLD}{name}{RESET}")?;
        out.flush()?;
        let mut tail = Tail::new(transcript);
        let mut pending = Vec::new();
        let mut finishing = false;
        loop {
            Self::drain(&mut tail, &mut pending, out)?;
            if finishing {
                writeln!(out, "{DIM}{}{RESET}", Self::DONE)?;
                return out.flush();
            }
            if done() {
                // The last entries land just after the done mark.
                thread::sleep(Duration::from_secs(1));
                finishing = true;
                continue;
            }
            thread::sleep(Self::POLL);
        }
    }

    fn drain(tail: &mut Tail, pending: &mut Vec<u8>, out: &mut dyn Write) -> io::Result<()> {
        tail.read(pending)?;
        while let Some(end) = pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            for shown in Self::render(&String::from_utf8_lossy(&line)) {
                writeln!(out, "{shown}")?;
            }
        }
        out.flush()
    }

    fn text(content: &Value) -> String {
        let text = match content {
            Value::String(text) => text.clone(),
            Value::Array(parts) => parts
                .iter()
                .filter_map(|part| part["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        Self::clean(&text)
    }

    /// What a tool call is for: its intent, else its most telling argument.
    fn intent(call: &Value) -> &str {
        let args = &call["arguments"];
        [&call["intent"], &args["i"], &args["intent"]]
            .into_iter()
            .chain(
                ["command", "path", "pattern", "query", "url"]
                    .iter()
                    .map(|key| &args[*key]),
            )
            .find_map(Value::as_str)
            .unwrap_or_default()
    }

    fn claude_intent(input: &Value) -> &str {
        [
            "description",
            "command",
            "file_path",
            "notebook_path",
            "pattern",
            "query",
            "url",
            "prompt",
            "path",
            "skill",
            "subject",
            "message",
        ]
        .into_iter()
        .filter_map(|key| input[key].as_str())
        .find(|text| !text.trim().is_empty())
        .unwrap_or_default()
    }

    fn error(text: &str) -> String {
        let first = text.trim().replace('\n', " ");
        format!(
            "{RED}{}{RESET}",
            Self::cut(&format!("✗ {first}"), Self::ERROR_CHARS)
        )
    }

    fn cut(text: &str, max: usize) -> String {
        if text.chars().count() <= max {
            return text.to_owned();
        }
        let mut cut: String = text.chars().take(max - 1).collect();
        cut.push('…');
        cut
    }

    /// Escape sequences and control characters removed, tabs as spaces (Spec lesson 8).
    pub fn clean(text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\x1b' => match chars.next() {
                    Some('[') => {
                        while chars
                            .next()
                            .is_some_and(|c| !('\x40'..='\x7e').contains(&c))
                        {
                        }
                    }
                    Some(']') => {
                        while let Some(c) = chars.next() {
                            if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                                break;
                            }
                        }
                    }
                    _ => {}
                },
                '\n' => out.push('\n'),
                '\t' => out.push(' '),
                c if c.is_control() => {}
                c => out.push(c),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{BLUE, DIM, RED, RESET, View};

    fn line(json: &str) -> Vec<String> {
        View::render(json)
    }

    #[test]
    fn user_assistant_tools_and_errors_render_as_in_eclips() {
        let user = line(&format!(
            r#"{{"type":"message","message":{{"role":"user","content":[{{"type":"text","text":"{}"}}]}}}}"#,
            (1..=20)
                .map(|n| format!("l{n}"))
                .collect::<Vec<_>>()
                .join("\\n")
        ));
        assert_eq!(user.len(), 13);
        assert!(user[0].contains("▶ user") && user[12] == "l12");

        let assistant = line(
            r#"{"type":"message","message":{"role":"assistant","content":[
            {"type":"thinking","thinking":"hidden"},
            {"type":"text","text":"Looking.\u001b[31m"},
            {"type":"toolCall","name":"bash","intent":"Listing files","arguments":{"command":"ls"}},
            {"type":"toolCall","name":"read","arguments":{"path":"src/lib.rs"}}],
            "stopReason":"error","errorMessage":"overloaded"}}"#,
        );
        assert_eq!(assistant[0], "Looking.");
        assert!(assistant[1].contains("⚙ bash  Listing files"));
        assert!(assistant[2].contains("⚙ read  src/lib.rs"));
        assert!(assistant[3].contains("✗ overloaded"));

        let failed = line(
            r#"{"type":"message","message":{"role":"toolResult","isError":true,"content":[{"type":"text","text":"boom\nmore"}]}}"#,
        );
        assert!(failed[0].contains("✗ boom more"));
        let fine = line(
            r#"{"type":"message","message":{"role":"toolResult","isError":false,"content":[]}}"#,
        );
        assert!(fine.is_empty());
        assert!(line(r#"{"type":"model_change"}"#).is_empty());
        assert!(line("not json").is_empty());
    }

    #[test]
    fn claude_messages_tools_and_errors_render_like_omp_s() {
        let prompt = (1..=20).map(|n| format!("l{n}\n")).collect::<String>();
        let user = line(
            &json!({"type": "user", "message": {"role": "user", "content": prompt}}).to_string(),
        );
        assert_eq!(user.len(), 13);
        assert!(user[0].contains("▶ user") && user[12] == "l12");

        let assistant = line(
            &json!({"type": "assistant", "message": {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "hidden"},
                {"type": "text", "text": "Looking.\u{1b}[31m\nThen."},
                {"type": "tool_use", "name": "Bash", "input": {"command": "ls", "description": "Listing files"}},
                {"type": "tool_use", "name": "Bash", "input": {"command": "ls\npwd", "description": ""}},
                {"type": "tool_use", "name": "Read", "input": {"file_path": "src/lib.rs", "limit": 5}},
                {"type": "tool_use", "name": "Grep", "input": {"path": "src", "pattern": "fn main"}}
            ]}})
            .to_string(),
        );
        let plain: Vec<String> = assistant.iter().map(|shown| View::clean(shown)).collect();
        assert_eq!(
            plain,
            [
                "Looking.",
                "Then.",
                "⚙ Bash  Listing files",
                "⚙ Bash  ls pwd",
                "⚙ Read  src/lib.rs",
                "⚙ Grep  fn main"
            ]
        );
        assert!(assistant[2].starts_with(DIM));
    }

    #[test]
    fn claude_tool_results_show_only_errors_and_never_an_empty_user() {
        let user = |content: serde_json::Value| {
            line(
                &json!({"type": "user", "message": {"role": "user", "content": content}})
                    .to_string(),
            )
        };
        let failed = user(json!([
            {"type": "tool_result", "is_error": true, "content": "boom\nmore"},
            {"type": "tool_result", "is_error": true, "content": [{"type": "text", "text": "bang"}]},
            {"type": "tool_result", "is_error": false, "content": "fine"},
            {"type": "tool_result", "content": [{"type": "text", "text": "fine"}]}
        ]));
        assert_eq!(
            failed,
            [
                format!("{RED}✗ boom more{RESET}"),
                format!("{RED}✗ bang{RESET}")
            ]
        );
        assert!(user(json!([{"type": "tool_result", "content": "fine"}])).is_empty());
        let mixed = user(json!([
            {"type": "tool_result", "content": "fine"},
            {"type": "text", "text": "go on"}
        ]));
        assert_eq!(mixed, [format!("{BLUE}▶ user{RESET}"), "go on".to_owned()]);
    }

    #[test]
    fn claude_meta_and_other_lines_show_nothing() {
        [
            json!({"type": "user", "isMeta": true, "message": {"role": "user", "content": "caveat"}}),
            json!({"type": "system", "content": "compacted"}),
            json!({"type": "attachment", "attachment": {"type": "file"}}),
        ]
        .iter()
        .for_each(|entry| assert!(line(&entry.to_string()).is_empty(), "{entry}"));
    }

    #[test]
    fn long_tool_lines_are_cut_and_control_characters_dropped() {
        let long = "x".repeat(300);
        let shown = line(&format!(
            r#"{{"type":"message","message":{{"role":"assistant","content":[{{"type":"toolCall","name":"bash","arguments":{{"i":"{long}"}}}}]}}}}"#
        ));
        let plain = View::clean(&shown[0]);
        assert_eq!(plain.chars().count(), 140);
        assert!(plain.ends_with('…'));
        assert_eq!(View::clean("a\u{7}b\u{1b}]0;title\u{7}c\td"), "abc d");
    }
}
