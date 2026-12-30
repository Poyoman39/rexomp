use std::path::PathBuf;

use crate::cli::current_session::CurrentSession;

/// One agy session and the files agy keeps of it.
#[derive(Clone)]
pub(super) struct Conversation {
    pub(super) id: String,
    /// agy's data dir.
    pub(super) data: PathBuf,
}

impl Conversation {
    pub(super) fn new(home: PathBuf, id: String) -> Conversation {
        Conversation {
            id,
            data: home.join(".gemini").join("antigravity-cli"),
        }
    }

    pub(super) fn dir(&self) -> PathBuf {
        self.data.join("brain").join(&self.id)
    }

    pub(super) fn transcript(&self) -> PathBuf {
        self.dir()
            .join(".system_generated/logs")
            .join(Self::TRANSCRIPT)
    }

    pub(super) const TRANSCRIPT: &'static str = "transcript_full.jsonl";

    pub(super) fn session(&self) -> CurrentSession {
        CurrentSession {
            id: self.id.clone(),
            transcript: self.transcript(),
        }
    }

    pub(super) fn messages(&self) -> PathBuf {
        self.dir().join(".system_generated/messages")
    }

    /// agy opens a new session for an id it does not know, without a word. One that never had a
    /// turn has no transcript yet.
    pub(super) fn check(&self) -> Result<(), String> {
        let saved = self
            .data
            .join("conversations")
            .join(format!("{}.db", self.id));
        if self.transcript().is_file() || saved.is_file() {
            return Ok(());
        }
        Err(format!(
            "agy has no session {} any more: {} is missing",
            self.id,
            self.transcript().display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::Conversation;

    #[test]
    fn a_session_agy_does_not_have_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let known = |id: &str| Conversation::new(tmp.path().to_owned(), id.to_owned());
        let error = known("gone").check().unwrap_err();
        assert!(error.contains("gone") && error.contains("transcript_full.jsonl"));

        let used = known("used").transcript();
        fs::create_dir_all(used.parent().unwrap()).unwrap();
        fs::write(used, "").unwrap();
        assert_eq!(known("used").check(), Ok(()));

        let data = known("new").data.join("conversations");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("new.db"), "").unwrap();
        assert_eq!(known("new").check(), Ok(()));
    }
}
