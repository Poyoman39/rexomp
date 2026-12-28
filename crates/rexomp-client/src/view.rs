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

    /// The lines one omp, Claude Code, Codex or agy transcript entry shows; nothing for entries
    /// that are not messages.
    pub fn render(line: &str) -> Vec<String> {
        serde_json::from_str(line)
            .map(|entry| Self::entry(&entry))
            .unwrap_or_default()
    }

    fn entry(entry: &Value) -> Vec<String> {
        let message = &entry["message"];
        let payload = &entry["payload"];
        match entry["type"].as_str() {
            Some("message") => Self::omp(message),
            Some("user") if entry["isMeta"] != true => Self::claude_user(&message["content"]),
            Some("assistant") => Self::claude_assistant(&message["content"]),
            Some("response_item") => Self::codex_call(payload),
            Some("event_msg") if payload["type"] == "item_completed" => {
                Self::codex_item(&payload["item"])
            }
            Some("USER_INPUT") => Self::agy_user(&entry["content"]),
            Some("PLANNER_RESPONSE") => Self::agy_reply(entry),
            Some("GENERIC") => Self::agy_failure(entry).into_iter().collect(),
            Some("SYSTEM_MESSAGE") => Self::agy_message(&entry["content"]),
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
                            out.push(Self::tool(part["name"].as_str(), Self::intent(part)));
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
                    out.push(Self::tool(block["name"].as_str(), intent));
                }
                _ => {}
            }
        }
        out
    }

    /// The calls the model makes itself. Messages are left to their `item_completed` line, which
    /// injected context does not have.
    fn codex_call(item: &Value) -> Vec<String> {
        let name = item["name"].as_str();
        match item["type"].as_str() {
            Some("function_call") if name != Some("untrusted_input") => {
                let arguments = item["arguments"]
                    .as_str()
                    .and_then(|arguments| serde_json::from_str(arguments).ok())
                    .unwrap_or(Value::Null);
                vec![Self::tool(name, Self::codex_intent(&arguments))]
            }
            // `exec` is a script: each call it makes has an `item_completed` line of its own.
            Some("custom_tool_call") if name != Some("exec") => {
                let input = item["input"].as_str().unwrap_or_default();
                let files = Self::patched_files(input);
                let intent = if files.is_empty() { input } else { &files };
                vec![Self::tool(name, intent)]
            }
            Some("custom_tool_call_output") => {
                let output = Self::text(&item["output"]);
                output
                    .starts_with("Script failed")
                    .then(|| {
                        Self::error(
                            output
                                .rsplit_once("Script error:\n")
                                .map_or("Script failed", |(_, error)| error),
                        )
                    })
                    .into_iter()
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn codex_item(item: &Value) -> Vec<String> {
        let (name, intent) = match item["type"].as_str() {
            Some("UserMessage") => {
                let text = Self::text(&item["content"]);
                return if text.trim().is_empty() {
                    Vec::new()
                } else {
                    Self::user(&text).collect()
                };
            }
            Some("AgentMessage") => {
                return Self::text(&item["content"])
                    .lines()
                    .map(str::to_owned)
                    .collect();
            }
            Some("CommandExecution") => (Some("exec_command"), Self::command(&item["command"])),
            Some("FileChange") => {
                let files: Vec<&str> = item["changes"]
                    .as_object()
                    .into_iter()
                    .flat_map(|changes| changes.keys().map(String::as_str))
                    .collect();
                (Some("apply_patch"), files.join(", "))
            }
            Some("McpToolCall" | "DynamicToolCall") => (
                item["tool"].as_str(),
                Self::codex_intent(&item["arguments"]).to_owned(),
            ),
            Some("ImageView") => {
                let path = item["path"].as_str().unwrap_or_default();
                let path = path.strip_prefix("file://").unwrap_or(path);
                (Some("view_image"), path.to_owned())
            }
            Some("Extension") => (
                item["kind"].as_str(),
                Self::first(item, &["query", "revisedPrompt"]).to_owned(),
            ),
            Some("WebSearch") => (Some("web_search"), Self::first(item, &["query"]).to_owned()),
            _ => return Vec::new(),
        };
        // Any other id is that of a call already shown from its `response_item` line; a hosted
        // web search has none.
        let shown = item["type"] == "WebSearch"
            || item["id"]
                .as_str()
                .is_some_and(|id| id.starts_with("exec-"));
        let failed = matches!(item["status"].as_str(), Some("failed" | "declined"))
            || item["result"]["isError"] == true;
        shown
            .then(|| Self::tool(name, &intent))
            .into_iter()
            .chain(failed.then(|| Self::codex_failure(item)))
            .collect()
    }

    fn codex_failure(item: &Value) -> String {
        let text = [
            &item["aggregated_output"],
            &item["stderr"],
            &item["error"],
            &item["error"]["message"],
            &item["result"]["content"],
        ]
        .into_iter()
        .map(Self::text)
        .find(|text| !text.trim().is_empty())
        .or_else(|| {
            item["exit_code"]
                .as_i64()
                .map(|code| format!("exit code {code}"))
        });
        Self::error(
            text.as_deref()
                .or(item["status"].as_str())
                .unwrap_or("failed"),
        )
    }

    /// What the user typed, without the metadata agy adds after it.
    fn agy_user(content: &Value) -> Vec<String> {
        let text = content.as_str().unwrap_or_default();
        let text = text.strip_prefix("<USER_REQUEST>\n").unwrap_or(text);
        let text = text
            .split_once("\n</USER_REQUEST>\n<ADDITIONAL_METADATA>")
            .map_or(text, |(typed, _)| typed);
        Self::agy_input(text)
    }

    fn agy_input(text: &str) -> Vec<String> {
        let text = Self::clean(text);
        if text.trim().is_empty() {
            return Vec::new();
        }
        Self::user(&text).collect()
    }

    fn agy_reply(entry: &Value) -> Vec<String> {
        let calls = entry["tool_calls"].as_array().into_iter().flatten();
        Self::text(&entry["content"])
            .lines()
            .map(str::to_owned)
            .chain(
                calls
                    .map(|call| Self::tool(call["name"].as_str(), Self::agy_intent(&call["args"]))),
            )
            .chain(entry["error"].as_str().map(Self::error))
            .collect()
    }

    fn agy_failure(entry: &Value) -> Option<String> {
        if let Some(error) = entry["error"].as_str() {
            return Some(Self::error(error));
        }
        let code = entry["exit_code"].as_i64().filter(|code| *code != 0)?;
        let output = Self::text(&entry["content"]);
        let output = output
            .split_once("\nCommand output:\n")
            .map(|(_, output)| output)
            .filter(|output| !output.trim().is_empty());
        Some(output.map_or_else(|| Self::error(&format!("exit code {code}")), Self::error))
    }

    /// A subagent gets its task, and later messages, from another conversation, named by its bare
    /// id. agy's own notices and its background tasks are not shown.
    fn agy_message(content: &Value) -> Vec<String> {
        content
            .as_str()
            .and_then(|content| content.split_once("\n<SYSTEM_MESSAGE>\n[Message] "))
            .and_then(|(_, message)| message.split_once(" content="))
            .filter(|(envelope, text)| {
                text.starts_with("REXOMP-PING")
                    || envelope
                        .split(' ')
                        .find_map(|field| field.strip_prefix("sender="))
                        .is_some_and(Self::is_conversation)
            })
            .map(|(_, text)| {
                Self::agy_input(text.strip_suffix("\n</SYSTEM_MESSAGE>").unwrap_or(text))
            })
            .unwrap_or_default()
    }

    fn is_conversation(sender: &str) -> bool {
        sender.len() == 36 && sender.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
    }

    /// The script of a `<shell> -lc <script>` command, else the whole command.
    fn command(argv: &Value) -> String {
        let argv: Vec<&str> = argv
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        match argv[..] {
            [_, "-lc" | "-c", script] => script.to_owned(),
            _ => argv.join(" "),
        }
    }

    fn patched_files(patch: &str) -> String {
        patch
            .lines()
            .filter_map(|line| {
                ["*** Add File: ", "*** Update File: ", "*** Delete File: "]
                    .iter()
                    .find_map(|header| line.strip_prefix(header))
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Whether a line belongs to this session: a Codex subagent's rollout starts with a copy of
    /// its parent's history, up to the ordinal its first line gives.
    fn own(entry: &Value, start: &mut Option<u64>) -> bool {
        if start.is_none() {
            *start = entry["payload"]["subagent_history_start_ordinal"].as_u64();
        }
        start.is_none_or(|start| {
            entry["ordinal"]
                .as_u64()
                .is_none_or(|ordinal| ordinal >= start)
        })
    }

    fn user(text: &str) -> impl Iterator<Item = String> {
        std::iter::once(format!("{BLUE}▶ user{RESET}"))
            .chain(text.lines().take(Self::USER_LINES).map(str::to_owned))
    }

    fn tool(name: Option<&str>, intent: &str) -> String {
        let name = Self::clean(name.unwrap_or("tool"));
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
        let mut start = None;
        let mut finishing = false;
        loop {
            Self::drain(&mut tail, &mut pending, &mut start, out)?;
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

    fn drain(
        tail: &mut Tail,
        pending: &mut Vec<u8>,
        start: &mut Option<u64>,
        out: &mut dyn Write,
    ) -> io::Result<()> {
        tail.read(pending)?;
        while let Some(end) = pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = pending.drain(..=end).collect();
            let Ok(entry) = serde_json::from_str::<Value>(&String::from_utf8_lossy(&line)) else {
                continue;
            };
            if !Self::own(&entry, start) {
                continue;
            }
            for shown in Self::entry(&entry) {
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
        Self::first(
            input,
            &[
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
            ],
        )
    }

    /// No `message`: what an agent writes to another one is encrypted.
    fn codex_intent(arguments: &Value) -> &str {
        Self::first(
            arguments,
            &[
                "title",
                "description",
                "cmd",
                "command",
                "path",
                "pattern",
                "query",
                "url",
                "task_name",
                "target",
                "explanation",
            ],
        )
    }

    fn agy_intent(args: &Value) -> &str {
        Self::first(
            args,
            &[
                "toolSummary",
                "CommandLine",
                "Path",
                "query",
                "Role",
                "Prompt",
                "ToolName",
                "Message",
                "text",
                "Action",
                "action",
            ],
        )
    }

    fn first<'a>(input: &'a Value, keys: &[&str]) -> &'a str {
        keys.iter()
            .filter_map(|key| input[*key].as_str())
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

    fn codex_call(payload: serde_json::Value) -> Vec<String> {
        line(&json!({"ordinal": 5, "type": "response_item", "payload": payload}).to_string())
    }

    fn codex_item(item: serde_json::Value) -> Vec<String> {
        line(
            &json!({"ordinal": 6, "type": "event_msg", "payload": {
                "type": "item_completed", "turn_id": "t", "item": item
            }})
            .to_string(),
        )
    }

    #[test]
    fn codex_messages_show_once_and_injected_context_never() {
        assert_eq!(
            codex_item(json!({"type": "UserMessage", "id": "u", "content": [
                {"type": "text", "text": "go on", "text_elements": []}
            ]})),
            [format!("{BLUE}▶ user{RESET}"), "go on".to_owned()]
        );
        assert_eq!(
            codex_item(json!({"type": "AgentMessage", "id": "msg_1", "content": [
                {"type": "Text", "text": "Looking.\u{1b}[31m\nThen."}
            ]})),
            ["Looking.", "Then."]
        );
        [
            ("user", "input_text"),
            ("developer", "input_text"),
            ("assistant", "output_text"),
        ]
        .into_iter()
        .for_each(|(role, kind)| {
            assert!(
                codex_call(json!({"type": "message", "role": role, "content": [
                    {"type": kind, "text": "Looking."}
                ]}))
                .is_empty(),
                "{role}"
            );
        });
        assert!(codex_call(json!({"type": "reasoning", "summary": []})).is_empty());
        assert!(
            codex_item(json!({"type": "Reasoning", "id": "rs_1", "summary_text": ["hm"]}))
                .is_empty()
        );
        assert!(line(r#"{"type":"turn_context","payload":{"model":"m"}}"#).is_empty());
    }

    #[test]
    fn codex_scripts_show_the_calls_they_make() {
        assert!(
            codex_call(
                json!({"type": "custom_tool_call", "name": "exec", "call_id": "call_1",
                "input": "await tools.exec_command({cmd: 'ls'})"})
            )
            .is_empty()
        );
        let shown = [
            json!({"type": "CommandExecution", "id": "exec-1", "status": "completed",
                "command": ["/bin/zsh", "-lc", "ls\npwd"], "exit_code": 0}),
            json!({"type": "FileChange", "id": "exec-2", "status": "completed",
                "changes": {"/r/a.rs": {"type": "update"}, "/r/b.rs": {"type": "add"}}}),
            json!({"type": "ImageView", "id": "exec-3", "path": "file:///r/a.png"}),
            json!({"type": "McpToolCall", "id": "exec-4", "status": "completed", "tool": "js",
                "arguments": {"code": "1", "title": "Count"}, "result": {"isError": false}}),
            json!({"type": "Extension", "id": "exec-5", "kind": "web.search", "query": "rust"}),
        ]
        .into_iter()
        .flat_map(codex_item)
        .map(|shown| View::clean(&shown))
        .collect::<Vec<_>>();
        assert_eq!(
            shown,
            [
                "⚙ exec_command  ls pwd",
                "⚙ apply_patch  /r/a.rs, /r/b.rs",
                "⚙ view_image  /r/a.png",
                "⚙ js  Count",
                "⚙ web.search  rust"
            ]
        );
    }

    #[test]
    fn a_direct_codex_call_shows_once_and_its_item_only_adds_the_failure() {
        let call = codex_call(json!({"type": "function_call", "name": "exec_command",
            "call_id": "call_1", "arguments": r#"{"cmd":"make"}"#}));
        assert_eq!(call, [format!("{DIM}⚙ exec_command  make{RESET}")]);
        let item = |status: &str, output: &str| {
            codex_item(
                json!({"type": "CommandExecution", "id": "call_1", "status": status,
                "command": ["/bin/zsh", "-lc", "make"], "exit_code": 2,
                "aggregated_output": output}),
            )
        };
        assert!(item("completed", "fine").is_empty());
        assert_eq!(
            item("failed", "boom\nmore"),
            [format!("{RED}✗ boom more{RESET}")]
        );
        assert_eq!(item("failed", ""), [format!("{RED}✗ exit code 2{RESET}")]);

        let patch = codex_call(json!({"type": "custom_tool_call", "name": "apply_patch",
            "input": "*** Begin Patch\n*** Update File: a.rs\n+x\n*** Delete File: b.rs\n*** End Patch"}));
        assert_eq!(View::clean(&patch[0]), "⚙ apply_patch  a.rs, b.rs");
        let message = codex_call(json!({"type": "function_call", "name": "send_message",
            "arguments": r#"{"target":"/root/a","message":"gAAAAAB"}"#}));
        assert_eq!(View::clean(&message[0]), "⚙ send_message  /root/a");
    }

    #[test]
    fn codex_failures_show_what_went_wrong() {
        let output = |head: &str, error: &str| {
            codex_call(
                json!({"type": "custom_tool_call_output", "call_id": "call_1", "output": [
                    {"type": "input_text", "text": format!("{head}\nWall time 0.1 seconds\nOutput:\n")},
                    {"type": "input_text", "text": error}
                ]}),
            )
        };
        assert_eq!(
            output("Script failed", "Script error:\nTypeError: x"),
            [format!("{RED}✗ TypeError: x{RESET}")]
        );
        assert!(output("Script completed", "fine").is_empty());
        let failed = codex_item(json!({"type": "McpToolCall", "id": "call_2", "tool": "js",
            "status": "completed", "arguments": {},
            "result": {"isError": true, "content": [{"type": "text", "text": "bang"}]}}));
        assert_eq!(failed, [format!("{RED}✗ bang{RESET}")]);
    }

    #[test]
    fn the_history_a_codex_subagent_inherits_is_not_its_own() {
        let mut start = None;
        let mut own = |entry: serde_json::Value| View::own(&entry, &mut start);
        assert!(!own(json!({"ordinal": 0, "type": "session_meta",
            "payload": {"subagent_history_start_ordinal": 4}})));
        assert!(!own(json!({"ordinal": 1, "type": "session_meta",
            "payload": {"subagent_history_start_ordinal": 2}})));
        assert!(!own(json!({"ordinal": 3, "type": "response_item"})));
        assert!(own(json!({"ordinal": 4, "type": "response_item"})));

        assert!(View::own(&json!({"type": "message"}), &mut None));
        assert!(View::own(
            &json!({"ordinal": 1, "type": "response_item"}),
            &mut None
        ));
    }

    fn agy_message(sender: &str, text: &str) -> Vec<String> {
        line(
            &json!({"step_index": 3, "source": "SYSTEM", "type": "SYSTEM_MESSAGE", "status": "DONE",
                "content": format!("The following is a <SYSTEM_MESSAGE> not actually sent by the user.\n\n<SYSTEM_MESSAGE>\n[Message] timestamp=2026-12-28T20:15:37Z sender={sender} priority=MESSAGE_PRIORITY_HIGH content={text}\n</SYSTEM_MESSAGE>")})
            .to_string(),
        )
    }

    #[test]
    fn agy_messages_and_tools_render_like_the_others() {
        let typed = |text: &str| {
            line(
                &json!({"step_index": 0, "source": "USER_EXPLICIT", "type": "USER_INPUT",
                    "status": "DONE", "content": format!("<USER_REQUEST>\n{text}\n</USER_REQUEST>\n<ADDITIONAL_METADATA>\nThe current local time is: x.\n\n<SKILL>body</SKILL>\n</ADDITIONAL_METADATA>")})
                .to_string(),
            )
        };
        assert_eq!(
            typed("/rx-spawn fix\nthe bug"),
            [
                format!("{BLUE}▶ user{RESET}"),
                "/rx-spawn fix".to_owned(),
                "the bug".to_owned()
            ]
        );
        assert_eq!(typed(&"l\n".repeat(20)).len(), 13);
        assert!(typed("").is_empty());

        let reply = line(
            &json!({"step_index": 1, "source": "MODEL", "type": "PLANNER_RESPONSE",
                "status": "DONE", "model": "m", "thinking": "hidden",
                "content": "Looking.\u{1b}[31m\nThen.", "tool_calls": [
                    {"name": "run_command", "args": {"CommandLine": "ls", "toolSummary": "Listing files"}},
                    {"name": "run_command", "args": {"CommandLine": "ls\npwd"}},
                    {"name": "read_file", "args": {"Path": "/r/a.rs", "StartLine": 1}},
                    {"name": "invoke_subagent", "args": {"Prompt": "p", "Role": "Reviewer", "TypeName": "self"}},
                    {"name": "wait"}
                ]})
            .to_string(),
        );
        assert!(reply[2].starts_with(DIM));
        let plain: Vec<String> = reply.iter().map(|shown| View::clean(shown)).collect();
        assert_eq!(
            plain,
            [
                "Looking.",
                "Then.",
                "⚙ run_command  Listing files",
                "⚙ run_command  ls pwd",
                "⚙ read_file  /r/a.rs",
                "⚙ invoke_subagent  Reviewer",
                "⚙ wait  "
            ]
        );
    }

    #[test]
    fn agy_failures_show_what_went_wrong() {
        let result = |fields: serde_json::Value| {
            let mut entry = json!({"step_index": 2, "source": "MODEL", "type": "GENERIC"});
            entry
                .as_object_mut()
                .unwrap()
                .extend(fields.as_object().unwrap().clone());
            line(&entry.to_string())
        };
        let exited = |code: i64, output: &str| {
            result(
                json!({"status": "DONE", "exit_code": code, "content": format!(
                    "Created At: x\nCompleted At: x\nCommand exited with code {code}.\n\nCommand output:\n{output}"
                )}),
            )
        };
        assert_eq!(
            result(json!({"status": "ERROR", "error": "file does not exist",
                "content": "Created At: x\nEncountered error in step execution: file does not exist"})),
            [format!("{RED}✗ file does not exist{RESET}")]
        );
        assert_eq!(
            exited(3, "boom\r\nmore\r\n"),
            [format!("{RED}✗ boom more{RESET}")]
        );
        assert_eq!(exited(3, ""), [format!("{RED}✗ exit code 3{RESET}")]);
        assert!(exited(0, "fine").is_empty());
        ["DONE", "RUNNING", "CANCELED"]
            .into_iter()
            .for_each(|status| {
                assert!(result(json!({"status": status, "content": "x"})).is_empty());
            });
        assert_eq!(
            line(
                &json!({"type": "PLANNER_RESPONSE", "status": "ERROR", "content": "Half",
                    "error": "overloaded"})
                .to_string()
            ),
            ["Half".to_owned(), format!("{RED}✗ overloaded{RESET}")]
        );
    }

    #[test]
    fn agy_system_messages_show_only_pings_and_other_conversations() {
        const PARENT: &str = "00000000-0000-4000-8000-000000000001";
        let shown = |text: &str| [format!("{BLUE}▶ user{RESET}"), text.to_owned()];
        assert_eq!(
            agy_message("system", "REXOMP-PING 7 done"),
            shown("REXOMP-PING 7 done")
        );
        assert_eq!(
            agy_message(PARENT, "REXOMP-PING 7 done"),
            shown("REXOMP-PING 7 done")
        );
        assert_eq!(
            agy_message(PARENT, "Review content=a.rs"),
            shown("Review content=a.rs")
        );
        assert_eq!(agy_message(PARENT, &"l\n".repeat(20)).len(), 13);
        assert!(agy_message("system", "Subagent x has gone idle").is_empty());
        assert!(agy_message(&format!("{PARENT}/task-13"), "Task finished").is_empty());
        assert!(line(r#"{"type":"SYSTEM_MESSAGE","content":"other"}"#).is_empty());
        assert!(line(r#"{"type":"CHECKPOINT","content":"summary"}"#).is_empty());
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
