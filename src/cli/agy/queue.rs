//! agy's message queue: `agentapi send-message` stores a message in the session's folder, and agy
//! takes it at the next step of its turn, or at once when idle. A message sent before the first turn
//! starts none.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rexomp_exec::{Cmd, Runner, System};
use serde::Deserialize;

use super::conversation::Conversation;
use super::shown::Shown;
use crate::cli::current_session::CurrentSession;
use crate::cli::delivery::{self, Queue};
use crate::cli::mailbox::Pane;

const SEND: Duration = Duration::from_secs(20);
/// An idle agy takes a message well within this.
const STUCK: Duration = Duration::from_secs(10);
/// A resumed agy loads its models after its API is up. A message sent before that fails, and so do
/// all those after it.
const LOADING: Duration = Duration::from_secs(10);

/// agy writes them soon after its TUI switches to another conversation. Its log, which says which
/// one, stays open: macOS tells of no write to it.
const SWITCHES: [&str; 2] = ["last_conversations.json", "agent_view_working_set.json"];

/// Where one agy process listens: `daemon/cli_<port>.json`, without its token.
#[derive(Deserialize)]
struct Daemon {
    pid: u32,
    #[serde(rename = "httpPort")]
    port: u16,
}

#[derive(Deserialize)]
struct Message {
    sender: String,
    content: String,
}

pub(super) struct AgyQueue {
    agy: PathBuf,
    conversation: Conversation,
    /// This launch's agy log.
    log: PathBuf,
    token: String,
    pane: Option<Pane>,
    /// The pid of this launch's agy, and when it started.
    child: Option<(u32, SystemTime)>,
}

impl AgyQueue {
    pub(super) fn new(
        agy: PathBuf,
        conversation: Conversation,
        log: PathBuf,
        token: String,
        pane: Option<Pane>,
    ) -> AgyQueue {
        AgyQueue {
            agy,
            conversation,
            log,
            token,
            pane,
            child: None,
        }
    }

    fn daemons(&self) -> PathBuf {
        self.conversation.data.join("daemon")
    }

    /// Our own agy's: another one's file is older, or names another pid.
    fn port(&self) -> Option<u16> {
        let (pid, started) = self.child?;
        fs::read_dir(self.daemons())
            .ok()?
            .flatten()
            .filter(|entry| {
                entry
                    .metadata()
                    .and_then(|meta| meta.modified())
                    .is_ok_and(|modified| modified >= started)
            })
            .filter_map(|entry| {
                serde_json::from_slice::<Daemon>(&fs::read(entry.path()).ok()?).ok()
            })
            .find(|daemon| daemon.pid == pid)
            .map(|daemon| daemon.port)
    }

    /// The messages rexomp sent that no turn took: their file, the file that marks them undelivered
    /// and their text.
    fn undelivered(&self) -> Vec<(PathBuf, PathBuf, String)> {
        let messages = self.conversation.messages();
        fs::read_dir(messages.join("undelivered"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|mark| {
                let mut name = mark.file_name();
                name.push(".json");
                let file = messages.join(name);
                let message: Message = serde_json::from_slice(&fs::read(&file).ok()?).ok()?;
                (message.sender == "system" && delivery::is_ours(&message.content))
                    .then(|| (file, mark.path(), message.content))
            })
            .collect()
    }
}

impl Queue for AgyQueue {
    fn started(&mut self, pid: u32) {
        // Some file systems date files with a coarser clock.
        self.child = Some((pid, SystemTime::now() - Duration::from_secs(1)));
    }

    fn shown(&self) -> Option<CurrentSession> {
        let shown = Conversation {
            id: Shown::read(&self.log)?,
            data: self.conversation.data.clone(),
        };
        Some(shown.session())
    }

    fn follow(&mut self, session: &CurrentSession) {
        self.conversation.id.clone_from(&session.id);
    }

    fn is_ready(&self) -> bool {
        let Some((_, started)) = self.child else {
            return false;
        };
        let Ok(last_turn) =
            fs::metadata(self.conversation.transcript()).and_then(|meta| meta.modified())
        else {
            return false;
        };
        let loaded =
            last_turn >= started || started.elapsed().is_ok_and(|elapsed| elapsed > LOADING);
        loaded && self.port().is_some()
    }

    fn send(&self, text: &str) -> Result<(), String> {
        let port = self.port().ok_or("agy's local API is not up")?;
        let cmd = Cmd::new(&self.agy, SEND)
            .args(["agentapi", "send-message", &self.conversation.id, text])
            .env("ANTIGRAVITY_LS_ADDRESS", format!("127.0.0.1:{port}"))
            .env("ANTIGRAVITY_CSRF_TOKEN", &self.token);
        match System.run(&cmd) {
            Ok(output) if output.success() => Ok(()),
            // It answers with JSON, errors too.
            Ok(output) => Err(format!(
                "agy agentapi: {}",
                serde_json::from_str::<serde_json::Value>(&output.stdout)
                    .ok()
                    .and_then(|answer| answer["error"].as_str().map(str::to_owned))
                    .unwrap_or_else(|| output.stderr.trim().to_owned())
            )),
            Err(error) => Err(error.to_string()),
        }
    }

    fn has(&self, start: &str) -> bool {
        self.undelivered()
            .iter()
            .any(|(_, _, text)| text.starts_with(start))
    }

    fn withdraw(&self) -> Result<Vec<String>, String> {
        self.undelivered()
            .into_iter()
            .map(|(file, mark, text)| {
                fs::remove_file(&file)
                    .and_then(|()| fs::remove_file(mark))
                    .map(|()| text)
                    .map_err(|error| format!("{}: {error}", file.display()))
            })
            .collect()
    }

    /// The user interrupted the turn that would have taken them. No hook says so: Rex tells the
    /// core that agy is idle.
    fn is_stuck(&self) -> bool {
        let old = |file: &Path| {
            fs::metadata(file)
                .and_then(|meta| meta.modified())
                .is_ok_and(|time| time.elapsed().is_ok_and(|age| age > STUCK))
        };
        self.undelivered().iter().any(|(file, ..)| old(file))
            && self.pane.as_ref().is_some_and(Pane::is_idle)
    }

    fn folders(&self) -> Vec<PathBuf> {
        vec![
            self.conversation.dir(),
            self.daemons(),
            self.conversation.data.join("cache"),
        ]
    }

    fn is_news(file: &Path) -> bool {
        file.file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name == Conversation::TRANSCRIPT
                    || SWITCHES.contains(&name)
                    || (name.starts_with("cli_") && name.ends_with(".json"))
            })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, SystemTime};

    use serde_json::json;

    use super::{AgyQueue, Conversation, LOADING, Queue};

    fn queue(home: &Path) -> AgyQueue {
        let conversation = Conversation::new(home.to_owned(), "u".to_owned());
        fs::create_dir_all(conversation.messages().join("undelivered")).unwrap();
        fs::create_dir_all(conversation.data.join("daemon")).unwrap();
        AgyQueue::new(
            "agy".into(),
            conversation,
            home.join("cli.log"),
            "t".to_owned(),
            None,
        )
    }

    #[test]
    fn only_the_api_of_our_own_agy_is_used() {
        let tmp = tempfile::tempdir().unwrap();
        let mut queue = queue(tmp.path());
        let write = |port: u16, pid: u32| {
            let file = queue.daemons().join(format!("cli_{port}.json"));
            let text = json!({"pid": pid, "httpPort": port, "csrfToken": "x"}).to_string();
            fs::write(&file, text).unwrap();
            fs::File::options().write(true).open(file).unwrap()
        };
        // Left by a dead agy whose pid ours has now.
        write(1, 7).set_modified(SystemTime::UNIX_EPOCH).unwrap();
        write(2, 8);
        queue.started(7);
        assert_eq!(queue.port(), None);
        assert!(queue.send("x").is_err());
        fs::write(
            queue.daemons().join("cli_3.json"),
            r#"{"pid":7,"httpPort":3}"#,
        )
        .unwrap();
        assert_eq!(queue.port(), Some(3));

        assert!(!queue.is_ready(), "no turn yet");
        let transcript = queue.conversation.transcript();
        fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        fs::write(&transcript, "").unwrap();
        assert!(queue.is_ready());

        let resumed = fs::File::options().write(true).open(transcript).unwrap();
        resumed.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        assert!(!queue.is_ready(), "its models may not be loaded");
        queue.child = Some((7, SystemTime::now() - LOADING * 2));
        assert!(queue.is_ready());
    }

    #[test]
    fn only_undelivered_messages_of_rexomp_are_withdrawn() {
        let tmp = tempfile::tempdir().unwrap();
        let queue = queue(tmp.path());
        let messages = queue.conversation.messages();
        let store = |id: &str, sender: &str, text: &str, waits: bool| {
            let message = json!({"id": id, "sender": sender, "content": text});
            fs::write(messages.join(format!("{id}.json")), message.to_string()).unwrap();
            if waits {
                fs::write(messages.join("undelivered").join(id), "").unwrap();
            }
        };
        store("a", "system", "REXOMP-PING 1 x", true);
        store("b", "system", "REXOMP-PING 2 x", false);
        store("c", "system", "Task done", true);
        store("d", "other", "REXOMP-PING 3 x", true);
        assert!(queue.has("REXOMP-PING 1") && !queue.has("REXOMP-PING 2"));
        assert!(!queue.is_stuck());
        assert_eq!(queue.withdraw(), Ok(vec!["REXOMP-PING 1 x".to_owned()]));
        assert_eq!(queue.withdraw(), Ok(Vec::new()));
        let left = |id: &str| messages.join(format!("{id}.json")).exists();
        assert!(!left("a") && left("b") && left("c") && left("d"));
        assert!(!messages.join("undelivered/a").exists());
    }

    #[test]
    fn after_a_switch_nothing_is_ready_before_the_new_conversations_first_turn() {
        let tmp = tempfile::tempdir().unwrap();
        let mut queue = queue(tmp.path());
        queue.child = Some((7, SystemTime::now() - LOADING * 2));
        fs::write(
            queue.daemons().join("cli_3.json"),
            r#"{"pid":7,"httpPort":3}"#,
        )
        .unwrap();
        let turn = |queue: &AgyQueue| {
            let transcript = queue.conversation.transcript();
            fs::create_dir_all(transcript.parent().unwrap()).unwrap();
            fs::write(&transcript, "").unwrap();
        };
        turn(&queue);
        assert!(queue.is_ready());
        assert_eq!(queue.shown(), None);

        fs::write(
            &queue.log,
            "I1230 09:40:29.265632    2592 conversation_manager.go:2490] Streaming conversation v\n",
        )
        .unwrap();
        let shown = queue.shown().unwrap();
        assert_eq!(shown.id, "v");
        queue.follow(&shown);
        assert_eq!(queue.conversation.transcript(), shown.transcript);
        assert!(queue.folders().contains(&queue.conversation.dir()));
        assert!(!queue.is_ready());
        turn(&queue);
        assert!(queue.is_ready());
    }

    #[test]
    fn a_message_waits_a_while_before_it_counts_as_stuck() {
        let tmp = tempfile::tempdir().unwrap();
        let queue = queue(tmp.path());
        let messages = queue.conversation.messages();
        let file = messages.join("a.json");
        fs::write(&file, r#"{"sender":"system","content":"REXOMP-PING 1 x"}"#).unwrap();
        fs::write(messages.join("undelivered/a"), "").unwrap();
        fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(60))
            .unwrap();
        // Without the core nobody says that agy is idle.
        assert!(!queue.is_stuck());
    }
}
