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

    /// The lines one transcript entry shows; nothing for entries that are not messages.
    pub fn render(line: &str) -> Vec<String> {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        if entry["type"] != "message" {
            return Vec::new();
        }
        let message = &entry["message"];
        let mut out = Vec::new();
        match message["role"].as_str() {
            Some("user") => {
                out.push(format!("{BLUE}▶ user{RESET}"));
                let text = Self::text(&message["content"]);
                out.extend(text.lines().take(Self::USER_LINES).map(str::to_owned));
            }
            Some("assistant") => {
                for part in message["content"].as_array().into_iter().flatten() {
                    match part["type"].as_str() {
                        Some("text") => {
                            let text = Self::clean(part["text"].as_str().unwrap_or_default());
                            out.extend(text.lines().map(str::to_owned));
                        }
                        Some("toolCall") => {
                            let name = Self::clean(part["name"].as_str().unwrap_or("tool"));
                            let line = format!("⚙ {name}  {}", Self::intent(part));
                            out.push(format!(
                                "{DIM}{}{RESET}",
                                Self::cut(&line, Self::TOOL_CHARS)
                            ));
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
    fn intent(call: &Value) -> String {
        let args = &call["arguments"];
        let text = [&call["intent"], &args["i"], &args["intent"]]
            .into_iter()
            .chain(
                ["command", "path", "pattern", "query", "url"]
                    .iter()
                    .map(|key| &args[*key]),
            )
            .find_map(Value::as_str)
            .unwrap_or_default();
        Self::clean(text).replace('\n', " ")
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
    use super::View;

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
