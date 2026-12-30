//! A pane's state for the tests of both hooks.

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;

use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;
use serde_json::Value;

use super::HookScope;
use crate::cli::mailbox::Reader;

pub const BLOCK: &str = "b1";

pub struct Fixture {
    _tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub dir: StateDir,
}

pub fn fixture() -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("repo");
    let dir = StateDir::new(tmp.path().join("state"));
    fs::create_dir_all(&root).unwrap();
    dir.create().unwrap();
    fs::create_dir_all(dir.memory()).unwrap();
    Fixture {
        _tmp: tmp,
        root,
        dir,
    }
}

impl Fixture {
    pub fn scope(&self, role: &str) -> HookScope {
        let slug = (role == "rexomp_tab").then(|| "w1".to_owned());
        HookScope {
            reader: Reader {
                role: role.to_owned(),
                block: BLOCK.to_owned(),
                slug: slug.clone(),
                sub: (role == "sub").then(|| "s1".to_owned()),
                is_caller: false,
            },
            native_refusal: None,
            natives: Value::Null,
            role: role.to_owned(),
            dir: StateDir::new(self.dir.path()),
            block: BLOCK.to_owned(),
            bin: PathBuf::from("/none/rexomp"),
            slug,
            parent: None,
            root: Some(self.root.clone()),
            config: None,
            home: None,
            respawn_note: Some("reopened".to_owned()),
            notices: Some("what's new".to_owned()),
        }
    }

    pub fn listen(&self) -> UnixListener {
        UnixListener::bind(self.dir.socket()).unwrap()
    }

    pub fn post(&self, target: &InboxTarget, id: &str) {
        let message = InboxMessage {
            id: id.to_owned(),
            kind: MessageKind::Item,
            from: "dashboard".to_owned(),
            text: format!("text of {id}"),
            reference: None,
        };
        assert!(Inbox::post_to(&self.dir, target, &message).unwrap());
    }

    pub fn is_done(&self, target: &InboxTarget, id: &str) -> bool {
        target
            .root(&self.dir)
            .unwrap()
            .join("done")
            .join(format!("{id}.json"))
            .exists()
    }
}

pub fn received(listener: &UnixListener) -> Option<Value> {
    listener.set_nonblocking(true).unwrap();
    let (stream, _) = listener.accept().ok()?;
    stream.set_nonblocking(false).unwrap();
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    let message: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(message["method"], "agent.report");
    Some(message["params"].clone())
}
