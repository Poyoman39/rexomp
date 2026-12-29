use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use rexomp_agent::AgentKind;
use rexomp_domain::calendar::Utc;
use serde_json::Value;

/// The last assistant message of a transcript is near its end: this much is read first.
const TAIL: u64 = 1024 * 1024;

pub struct LastAnswer;

impl LastAnswer {
    /// What `agent` last said in `transcript`, unless it said it before `since` (Unix ms).
    pub fn read(agent: &str, transcript: &Path, since: u64) -> io::Result<Option<String>> {
        let agent = AgentKind::parse(agent).map_err(io::Error::other)?;
        Self::read_from(agent, transcript, since, TAIL)
    }

    fn read_from(
        agent: AgentKind,
        transcript: &Path,
        since: u64,
        tail: u64,
    ) -> io::Result<Option<String>> {
        let mut file = File::open(transcript)?;
        let start = file.metadata()?.len().saturating_sub(tail);
        let mut bytes = Vec::new();
        file.seek(SeekFrom::Start(start))?;
        file.read_to_end(&mut bytes)?;
        let found = Self::last(agent, &String::from_utf8_lossy(&bytes), since);
        if found.is_some() || start == 0 {
            return Ok(found);
        }
        bytes.clear();
        file.seek(SeekFrom::Start(0))?;
        file.read_to_end(&mut bytes)?;
        Ok(Self::last(agent, &String::from_utf8_lossy(&bytes), since))
    }

    fn last(agent: AgentKind, text: &str, since: u64) -> Option<String> {
        let mut answers = text
            .lines()
            .rev()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .take_while(|line| !Self::before(line, since))
            .filter_map(|line| agent.answer(&line));
        let last = answers.next()?;
        let mut parts = vec![last.text];
        if last.message.is_some() {
            parts.extend(
                answers
                    .take_while(|part| part.message == last.message)
                    .map(|part| part.text),
            );
        }
        parts.reverse();
        Some(parts.join("\n\n"))
    }

    /// Compared in whole seconds, all that agy writes.
    fn before(line: &Value, since: u64) -> bool {
        line["timestamp"]
            .as_str()
            .or_else(|| line["created_at"].as_str())
            .and_then(Utc::parse_rfc3339)
            .is_some_and(|at| at / 1000 < since / 1000)
    }
}

#[cfg(test)]
mod tests {
    use rexomp_agent::AgentKind;
    use rexomp_domain::calendar::Utc;
    use serde_json::{Value, json};

    use super::LastAnswer;

    const EARLY: &str = "2026-12-28T10:00:00Z";
    const LATE: &str = "2026-12-28T10:05:00.250Z";

    fn at(agent: AgentKind, time: &str, text: &str) -> Value {
        match agent {
            AgentKind::Omp => json!({"type": "message", "timestamp": time, "message": {
            "role": "assistant", "content": [
                {"type": "thinking", "thinking": "hidden"},
                {"type": "text", "text": text},
                {"type": "toolCall", "name": "bash"}
            ]}}),
            AgentKind::Claude => json!({"type": "assistant", "timestamp": time, "message": {
                "id": time, "role": "assistant", "content": [{"type": "text", "text": text}]}}),
            AgentKind::Codex => json!({"type": "event_msg", "timestamp": time, "payload": {
                "type": "item_completed", "item": {
                    "type": "AgentMessage", "content": [{"type": "Text", "text": text}]}}}),
            AgentKind::Agy => json!({"type": "PLANNER_RESPONSE", "created_at": time,
                "thinking": "hidden", "content": text}),
        }
    }

    fn user(agent: AgentKind) -> Value {
        match agent {
            AgentKind::Omp => json!({"type": "message", "timestamp": LATE, "message": {
                "role": "toolResult", "content": [{"type": "text", "text": "tool output"}]}}),
            AgentKind::Claude => json!({"type": "user", "timestamp": LATE, "message": {
                "role": "user", "content": [{"type": "text", "text": "tool output"}]}}),
            AgentKind::Codex => json!({"type": "event_msg", "timestamp": LATE, "payload": {
                "type": "item_completed", "item": {
                    "type": "UserMessage", "content": [{"type": "Text", "text": "tool output"}]}}}),
            AgentKind::Agy => {
                json!({"type": "GENERIC", "created_at": LATE, "content": "tool output"})
            }
        }
    }

    #[test]
    fn the_last_assistant_text_of_the_turn_is_found_in_every_harness() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("t.jsonl");
        let since = Utc::parse_rfc3339("2026-12-28T10:04:00Z").unwrap();
        for name in AgentKind::NAMES {
            let agent = AgentKind::parse(name).unwrap();
            let read = |lines: &[Value], tail| {
                let text: Vec<String> = lines.iter().map(Value::to_string).collect();
                std::fs::write(&path, text.join("\n") + "\n").unwrap();
                LastAnswer::read_from(agent, &path, since, tail).unwrap()
            };
            let old = at(agent, EARLY, "the turn before");
            let new = at(agent, LATE, "fixed in a.rs");
            let lines = [old.clone(), new, user(agent)];
            // The second read starts inside the last line, so it falls back to the whole file.
            for tail in [1024 * 1024, 20] {
                assert_eq!(
                    read(&lines, tail).as_deref(),
                    Some("fixed in a.rs"),
                    "{name}"
                );
            }
            // A turn that said nothing never repeats the answer of the one before.
            assert_eq!(read(&[old, user(agent)], 1024 * 1024), None, "{name}");
        }
    }

    #[test]
    fn a_claude_message_split_over_lines_is_whole_again() {
        let lines = [
            at(AgentKind::Claude, EARLY, "another message"),
            at(AgentKind::Claude, LATE, "one"),
            at(AgentKind::Claude, LATE, "two"),
        ]
        .map(|line| line.to_string())
        .join("\n");
        assert_eq!(
            LastAnswer::last(AgentKind::Claude, &lines, 0).as_deref(),
            Some("one\n\ntwo")
        );
    }
}
