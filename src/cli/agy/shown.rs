use std::fs;
use std::path::Path;

use crate::cli::hook_kit::files::SessionFiles;

/// The conversation agy's TUI shows. Its hooks cannot tell: a message sent to a conversation the
/// user left starts a hidden turn there, and `/btw` runs as a main conversation of its own. agy
/// logs each switch, before any turn.
pub(in crate::cli) struct Shown;

impl Shown {
    const SOURCE: &'static str = "conversation_manager.go:";
    const SWITCH: &'static str = "Streaming conversation ";

    /// `None` when agy has logged no switch, not even that of its start.
    pub(in crate::cli) fn read(log: &Path) -> Option<String> {
        let bytes = fs::read(log).ok()?;
        // agy may be writing the last line.
        let end = bytes.iter().rposition(|byte| *byte == b'\n')?;
        bytes[..end]
            .rsplit(|byte| *byte == b'\n')
            .find_map(|line| Self::switch(std::str::from_utf8(line).ok()?))
            .map(str::to_owned)
    }

    fn switch(line: &str) -> Option<&str> {
        let (head, text) = line.split_once("] ")?;
        head.contains(Self::SOURCE)
            .then(|| text.strip_prefix(Self::SWITCH))
            .flatten()
            .filter(|id| SessionFiles::is_plain(id))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::Shown;

    #[test]
    fn the_last_switch_agy_logged_wins_and_a_subagents_view_is_none() {
        let tmp = tempfile::tempdir().unwrap();
        let log = tmp.path().join("cli.log");
        assert_eq!(Shown::read(&log), None);
        let start = "I1230 09:40:08.278646    1684 server.go:1588] Starting conversation update stream for a-1\n";
        fs::write(&log, start).unwrap();
        assert_eq!(Shown::read(&log), None);

        let switch = |id: &str| {
            format!(
                "I1230 09:40:08.278753    1684 conversation_manager.go:2490] Streaming conversation {id}"
            )
        };
        let rest = "I1230 09:46:58.736717       1 conversation_manager.go:3542] Streaming subagent updates for c-3\n\
                    E1230 09:46:59.000000       1 server.go:1] Streaming conversation d-4\n";
        let text = format!("{start}{}\n{}\n{rest}", switch("a-1"), switch("b-2"));
        fs::write(&log, format!("{text}{}", switch("e-"))).unwrap();
        assert_eq!(Shown::read(&log).as_deref(), Some("b-2"));
    }
}
