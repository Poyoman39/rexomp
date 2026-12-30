//! The core's Unix socket (§12.7): JSON-RPC 2.0, one message per line, peers of this uid only.
//! Every handler is short; nothing here gates a client, which can always fall back to intents.

use std::collections::BTreeMap;
use std::fs::{self, DirBuilder};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use rexomp_domain::naming::{ROLE_CORE, ROLE_MASTER, ROLE_REXOMP_TAB};
use rexomp_domain::ops::{ClientInfo, ClientKind, Op};
use rexomp_domain::state::Master;
use rexomp_exec::Process;
use rexomp_proto::rpc::{
    AgentReport, AgentStatus, CoreStatus, HelloResult, INVALID_PARAMS, InboxAvailable,
    METHOD_NOT_FOUND, MasterRegister, Message, Subscribe, Version, method, notification,
};
use rexomp_rex::events::RexEvents;
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::inbox::InboxTarget;
use rexomp_store::intents::Intents;
use rexomp_store::paths::StateDir;
use rexomp_store::status::CoreStatus as DiskStatus;
use serde_json::{Value, json};

use crate::actor::Event;

/// How long a write to a subscriber may block before the subscriber is dropped.
const SUBSCRIBER_WRITE_TIMEOUT: Duration = Duration::from_millis(500);

/// A connection that asked for notifications.
struct Subscriber {
    connection: u64,
    topics: Vec<String>,
    master: Option<String>,
    /// The rexompTab slug a tab's extension subscribed for, to hear of its own inbox.
    tab: Option<String>,
    agent: Option<String>,
    sub: Option<String>,
    stream: UnixStream,
}

#[derive(Default)]
struct Inner {
    next: u64,
    subscribers: Vec<Subscriber>,
    agents: AgentStatus,
    /// The records of background jobs, by block and id: never the agent's own state.
    jobs: BTreeMap<String, BTreeMap<String, Value>>,
}

/// What Rex heard from the programs of one block.
pub(crate) struct Records {
    /// The agent's own record.
    pub(crate) own: Option<Value>,
    pub(crate) job_working: bool,
}

/// What the core keeps in memory: subscribers and the agents' last reports. Disk has the rest.
#[derive(Default)]
pub(crate) struct Hub {
    inner: Mutex<Inner>,
}

impl Hub {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Sends to every subscriber of `topic`; a subscriber that cannot take it is dropped.
    pub(crate) fn broadcast(&self, topic: &str, method: &str, params: Value) {
        let line = Message::notification(method, params).line();
        self.lock().subscribers.retain_mut(|sub| {
            !sub.topics.iter().any(|t| t == topic) || sub.stream.write_all(line.as_bytes()).is_ok()
        });
    }

    /// Sends to the subscribers registered as `master`.
    pub(crate) fn send_to_master(&self, master: &str, method: &str, params: Value) -> bool {
        self.send_to(|sub| sub.master.as_deref() == Some(master), method, params)
    }

    /// Tells the one reader of an inbox that `count` messages wait. The masters' inbox has many
    /// readers and its own order (§6.4).
    pub(crate) fn announce(&self, target: &InboxTarget, count: usize) -> bool {
        let mut params = InboxAvailable {
            count,
            ..InboxAvailable::default()
        };
        match target {
            InboxTarget::Masters => return false,
            InboxTarget::Tab(slug) => params.tab = Some(slug.clone()),
            InboxTarget::Agent(block) => params.agent = Some(block.clone()),
            InboxTarget::Sub(id) => params.sub = Some(id.clone()),
        }
        self.send_to(
            |reader| match target {
                InboxTarget::Masters => false,
                InboxTarget::Tab(slug) => reader.tab.as_ref() == Some(slug),
                InboxTarget::Agent(block) => reader.agent.as_ref() == Some(block),
                InboxTarget::Sub(id) => reader.sub.as_ref() == Some(id),
            },
            notification::INBOX_AVAILABLE,
            json!(params),
        )
    }

    /// Sends to the subscribers `to` picks; one that cannot take it is dropped.
    fn send_to(&self, to: impl Fn(&Subscriber) -> bool, method: &str, params: Value) -> bool {
        let line = Message::notification(method, params).line();
        let mut sent = false;
        self.lock().subscribers.retain_mut(|sub| {
            if !to(sub) {
                return true;
            }
            let ok = sub.stream.write_all(line.as_bytes()).is_ok();
            sent |= ok;
            ok
        });
        sent
    }

    /// Masters with a live subscription.
    pub(crate) fn masters(&self) -> Vec<String> {
        let mut masters: Vec<String> = self
            .lock()
            .subscribers
            .iter()
            .filter_map(|s| s.master.clone())
            .collect();
        masters.sort_unstable();
        masters.dedup();
        masters
    }

    pub(crate) fn subscribers(&self) -> usize {
        self.lock().subscribers.len()
    }

    pub(crate) fn set_status(&self, block: &str, id: String, status: Value) {
        let mut inner = self.lock();
        if id == RexEvents::OWN {
            inner.agents.statuses.insert(block.to_owned(), status);
        } else {
            let jobs = inner.jobs.entry(block.to_owned()).or_default();
            jobs.insert(id, status);
        }
    }

    pub(crate) fn remove_status(&self, block: &str, ids: &[String]) {
        let mut inner = self.lock();
        for id in ids {
            if id == RexEvents::OWN {
                inner.agents.statuses.remove(block);
            } else if let Some(jobs) = inner.jobs.get_mut(block) {
                jobs.remove(id);
            }
        }
    }

    /// Replaces what is known of `block` by all its records, read from Rex.
    pub(crate) fn set_records(&self, block: &str, records: Vec<Value>) {
        {
            let mut inner = self.lock();
            inner.agents.statuses.remove(block);
            inner.jobs.remove(block);
        }
        for record in records {
            let id = RexEvents::record_id(&record);
            self.set_status(block, id, json!({ "record": record }));
        }
    }

    pub(crate) fn records(&self, block: &str) -> Records {
        let inner = self.lock();
        Records {
            own: inner
                .agents
                .statuses
                .get(block)
                .map(|status| status["record"].clone()),
            job_working: inner.jobs.get(block).is_some_and(|jobs| {
                jobs.values()
                    .any(|status| status["record"]["state"] == "working")
            }),
        }
    }

    pub(crate) fn forget_block(&self, block: &str) {
        let mut inner = self.lock();
        inner.agents.statuses.remove(block);
        inner.agents.reports.remove(block);
        inner.jobs.remove(block);
    }
}

/// Block → (Rex session, window).
pub(crate) type Locate = dyn Fn(&str) -> Option<(String, String)> + Send + Sync;

pub(crate) struct Server {
    pub(crate) dir: StateDir,
    pub(crate) hub: Arc<Hub>,
    pub(crate) events: Sender<Event>,
    /// A block's Rex session and window, when Rex knows it.
    pub(crate) locate: Box<Locate>,
    pub(crate) plugins: Arc<crate::plugins::Hosting>,
}

impl Server {
    /// Binds the socket (the caller is the leader, so a socket file there is stale) and serves
    /// connections on threads.
    pub(crate) fn start(self: Arc<Self>) -> io::Result<PathBuf> {
        let path = self.dir.socket();
        if let Some(parent) = path.parent().filter(|parent| *parent != self.dir.path()) {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)?;
        }
        match fs::remove_file(&path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        let server = Arc::clone(&self);
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if !Self::same_user(&stream) {
                    continue;
                }
                let server = Arc::clone(&server);
                thread::spawn(move || server.serve(stream));
            }
        });
        Ok(path)
    }

    /// Only this user's processes may talk to the core (§12.7).
    fn same_user(stream: &UnixStream) -> bool {
        let fd = stream.as_raw_fd();
        // SAFETY: `getuid` takes no arguments and reads only this process's credentials.
        let me = unsafe { libc::getuid() };
        Self::peer_uid(fd).is_some_and(|uid| uid == me)
    }

    #[cfg(target_os = "macos")]
    fn peer_uid(fd: i32) -> Option<u32> {
        let (mut uid, mut gid) = (0, 0);
        // SAFETY: getpeereid writes two integers we own; `fd` is a live socket.
        (unsafe { libc::getpeereid(fd, &mut uid, &mut gid) } == 0).then_some(uid)
    }

    #[cfg(not(target_os = "macos"))]
    fn peer_uid(fd: i32) -> Option<u32> {
        let mut cred = libc::ucred {
            pid: 0,
            uid: 0,
            gid: 0,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // SAFETY: SO_PEERCRED fills a ucred we own, of the size we pass; `fd` is a live socket.
        let ok = unsafe {
            libc::getsockopt(
                fd,
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        } == 0;
        ok.then_some(cred.uid)
    }

    fn serve(&self, stream: UnixStream) {
        let Ok(reader) = stream.try_clone() else {
            return;
        };
        let connection = {
            let mut inner = self.hub.lock();
            inner.next += 1;
            inner.next
        };
        let mut writer = stream;
        for line in BufReader::new(reader).lines() {
            let Ok(line) = line else {
                break;
            };
            let Ok(message) = serde_json::from_str::<Message>(&line) else {
                continue;
            };
            if let Some(reply) = self.handle(&message, &writer, connection)
                && writer.write_all(reply.line().as_bytes()).is_err()
            {
                break;
            }
        }
        self.hub
            .lock()
            .subscribers
            .retain(|sub| sub.connection != connection);
    }

    fn handle(&self, message: &Message, stream: &UnixStream, connection: u64) -> Option<Message> {
        if let Some(answer) = self.plugins.handle(message) {
            return answer;
        }
        let method = message.method.as_deref()?;
        let id = message.id;
        let reply = |result: Value| id.map(|id| Message::reply(id, result));
        let invalid = || id.map(|id| Message::failure(id, INVALID_PARAMS, "invalid params"));
        match method {
            method::HELLO => reply(json!(HelloResult {
                protocol: Version::CURRENT,
                core_version: env!("CARGO_PKG_VERSION").to_owned(),
                project: self
                    .dir
                    .path()
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            })),
            method::INTENTS_KICK => {
                let _ = self.events.send(Event::Kick);
                reply(Value::Null)
            }
            method::CORE_STATUS => reply(json!(self.status())),
            method::SUBSCRIBE => {
                let Some(subscribe) = message.params::<Subscribe>() else {
                    return invalid();
                };
                let Ok(stream) = stream.try_clone() else {
                    return invalid();
                };
                if stream
                    .set_write_timeout(Some(SUBSCRIBER_WRITE_TIMEOUT))
                    .is_err()
                {
                    return invalid();
                }
                self.hub.lock().subscribers.push(Subscriber {
                    connection,
                    topics: subscribe.topics,
                    master: subscribe.master.clone(),
                    tab: subscribe.tab.clone(),
                    agent: subscribe.agent.clone(),
                    sub: subscribe.sub.clone(),
                    stream,
                });
                if [
                    subscribe.master,
                    subscribe.tab,
                    subscribe.agent,
                    subscribe.sub,
                ]
                .iter()
                .any(Option::is_some)
                {
                    let _ = self.events.send(Event::InboxChanged);
                }
                reply(Value::Null)
            }
            method::MASTER_REGISTER => {
                let Some(register) = message.params::<MasterRegister>() else {
                    return invalid();
                };
                self.register(register);
                reply(Value::Null)
            }
            method::AGENT_REPORT => {
                let Some(report) = message.params::<AgentReport>() else {
                    return invalid();
                };
                self.report(report);
                reply(Value::Null)
            }
            method::AGENT_STATUS => id.map(|id| Message::reply(id, &self.hub.lock().agents)),
            _ => id.map(|id| Message::failure(id, METHOD_NOT_FOUND, format!("no method {method}"))),
        }
    }

    fn status(&self) -> CoreStatus {
        CoreStatus {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            pending: DiskStatus::read(&self.dir).map_or(0, |d| d.pending),
            masters: self.hub.masters().len(),
            subscribers: self.hub.subscribers(),
        }
    }

    /// A master's extension is up: record it (an intent, like any other write) and apply now.
    fn register(&self, register: MasterRegister) {
        let session = (self.locate)(&register.block).unwrap_or_default();
        let now = SystemClock.millis();
        let master = Master {
            id: register.block.clone(),
            block: register.block,
            rex_session: session.0,
            window: session.1,
            pid: Some(register.pid),
            pid_started: Process::started(register.pid),
            session_file: register.session_file,
            agent: None,
            model: None,
            effort: None,
            defaults: None,
            started_at: now,
            last_active_at: now,
            dashboard_block: None,
        };
        self.plugins
            .master_started(&serde_json::to_value(&master).unwrap_or_default());
        self.queue(Op::MasterStarted { master });
    }

    fn report(&self, report: AgentReport) {
        if let (Some(slug), Some(file), Some(ROLE_REXOMP_TAB)) =
            (&report.slug, &report.transcript, report.role.as_deref())
        {
            self.queue(Op::RexompTabTranscript {
                slug: slug.clone(),
                file: file.clone(),
            });
        }
        if let (None, None, Some(file)) = (&report.slug, &report.sub, &report.transcript) {
            self.queue(Op::SideAgentTranscript {
                block: report.block.clone(),
                file: file.clone(),
            });
        }
        if let (Some(id), Some(transcript)) = (&report.sub, &report.transcript) {
            self.queue(Op::SubTranscript {
                id: id.clone(),
                session: report.session.clone(),
                transcript: transcript.clone(),
            });
        }
        if report.role.as_deref() == Some(ROLE_MASTER) && report.state.is_some() {
            let now = SystemClock.millis();
            self.queue(Op::MasterActive {
                id: report.block.clone(),
                at: now,
            });
        }
        let mut inner = self.hub.lock();
        let entry = inner
            .agents
            .reports
            .entry(report.block.clone())
            .or_default();
        entry.block.clone_from(&report.block);
        // Another conversation has its own list, in its transcript.
        if entry.transcript.is_some()
            && report.transcript.is_some()
            && entry.transcript != report.transcript
        {
            entry.todo = None;
        }
        for (slot, value) in [
            (&mut entry.role, report.role),
            (&mut entry.slug, report.slug),
            (&mut entry.state, report.state),
            (&mut entry.activity, report.activity),
            (&mut entry.transcript, report.transcript),
        ] {
            if value.is_some() {
                *slot = value;
            }
        }
        if report.todo.is_some() {
            entry.todo = report.todo;
        }
    }

    pub(crate) fn queue(&self, op: Op) {
        let client = ClientInfo {
            kind: ClientKind::Core,
            pid: std::process::id(),
            role: Some(ROLE_CORE.to_owned()),
            block: None,
        };
        match Intents::append(&self.dir, &SystemClock, client, op) {
            Ok(_) => {
                let _ = self.events.send(Event::Kick);
            }
            Err(error) => tracing::error!("queueing an intent: {error}"),
        }
    }
}

/// Removes the socket on drop, so a stopped core leaves no stale file behind.
pub(crate) struct SocketFile(pub(crate) PathBuf);

impl Drop for SocketFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use rexomp_proto::rpc::{
        ClientHello, Hello, InboxAvailable, Message, StateChanged, Subscribe, Version, method,
        notification, topic,
    };
    use rexomp_store::inbox::InboxTarget;
    use rexomp_store::intents::Intents;
    use rexomp_store::paths::StateDir;
    use serde_json::json;

    use super::{Hub, Server, Subscriber};
    use crate::actor::Event;

    fn hello() -> Hello {
        Hello {
            protocol: Version::CURRENT,
            client: ClientHello {
                kind: "cli".to_owned(),
                version: "test".to_owned(),
                pid: 1,
                role: None,
                block: None,
            },
        }
    }

    #[test]
    fn serves_hello_status_kick_registers_and_notifications() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        let (events, received) = mpsc::channel();
        let hub = Arc::new(Hub::default());
        let server = Arc::new(Server {
            dir: dir.clone(),
            hub: Arc::clone(&hub),
            events,
            locate: Box::new(|_| Some(("session:s".to_owned(), "window:w".to_owned()))),
            plugins: crate::plugins::Hosting::new(Arc::clone(&hub), dir.clone(), None),
        });
        let path = Arc::clone(&server).start().unwrap();
        let stream = UnixStream::connect(&path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        let mut call = |message: Message| {
            writer.write_all(message.line().as_bytes()).unwrap();
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            serde_json::from_str::<Message>(&line).unwrap()
        };
        let hello = call(Message::request(1, method::HELLO, hello()));
        assert_eq!(hello.result.unwrap()["protocol"]["major"], 2);
        assert_eq!(
            call(Message::request(2, "no.such", ())).error.unwrap().code,
            super::METHOD_NOT_FOUND
        );
        call(Message::request(3, method::INTENTS_KICK, ()));
        assert!(matches!(received.recv().unwrap(), Event::Kick));
        let subscribe = Subscribe {
            topics: vec![topic::STATE.to_owned()],
            master: Some("m1".to_owned()),
            ..Subscribe::default()
        };
        call(Message::request(4, method::SUBSCRIBE, subscribe));
        assert_eq!(hub.masters(), ["m1"]);
        let register =
            json!({"id": "m1", "block": "block:m", "pid": 7, "session_file": "/t.jsonl"});
        call(Message::request(5, method::MASTER_REGISTER, register));
        let queued = Intents::list(&dir).unwrap();
        assert_eq!(queued.len(), 1);
        let status = call(Message::request(6, method::CORE_STATUS, ()));
        assert_eq!(status.result.unwrap()["pending"], 1);
        hub.broadcast(
            topic::STATE,
            notification::STATE_CHANGED,
            json!(StateChanged {
                topic: "state".to_owned(),
                rev: 3
            }),
        );
        let note = call(Message::request(7, method::AGENT_STATUS, ()));
        assert_eq!(note.method.as_deref(), Some(notification::STATE_CHANGED));
    }

    #[test]
    fn a_closed_connection_drops_its_subscribers() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        let (events, _received) = mpsc::channel();
        let hub = Arc::new(Hub::default());
        let server = Arc::new(Server {
            dir: dir.clone(),
            hub: Arc::clone(&hub),
            events,
            locate: Box::new(|_| None),
            plugins: crate::plugins::Hosting::new(Arc::clone(&hub), dir, None),
        });
        let (mut client, served) = UnixStream::pair().unwrap();
        let serving = thread::spawn(move || server.serve(served));
        for master in ["b", "a", "b"] {
            let subscribe = Subscribe {
                topics: vec![topic::STATE.to_owned()],
                master: Some(master.to_owned()),
                ..Subscribe::default()
            };
            client
                .write_all(
                    Message::request(1, method::SUBSCRIBE, subscribe)
                        .line()
                        .as_bytes(),
                )
                .unwrap();
            let mut line = String::new();
            BufReader::new(&client).read_line(&mut line).unwrap();
        }
        assert_eq!(hub.masters(), ["a", "b"]);
        client.shutdown(std::net::Shutdown::Write).unwrap();
        serving.join().unwrap();
        assert_eq!(hub.subscribers(), 0);
    }

    #[test]
    fn another_transcript_drops_the_reported_todo() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        let (events, _received) = mpsc::channel();
        let hub = Arc::new(Hub::default());
        let server = Server {
            dir: dir.clone(),
            hub: Arc::clone(&hub),
            events,
            locate: Box::new(|_| None),
            plugins: crate::plugins::Hosting::new(Arc::clone(&hub), dir, None),
        };
        for (transcript, todo, kept) in [
            (None, Some("a"), Some("a")),
            (Some("/1"), None, Some("a")),
            (Some("/1"), None, Some("a")),
            (Some("/2"), None, None),
            (Some("/3"), Some("b"), Some("b")),
            (None, None, Some("b")),
        ] {
            server.report(rexomp_proto::rpc::AgentReport {
                block: "b".to_owned(),
                transcript: transcript.map(str::to_owned),
                todo: todo.map(|todo| json!(todo)),
                ..Default::default()
            });
            let reported = hub.lock().agents.reports["b"].todo.clone();
            assert_eq!(reported, kept.map(|todo| json!(todo)), "{transcript:?}");
        }
    }

    #[test]
    fn a_job_s_record_or_its_removal_never_changes_the_agent_s_status() {
        let hub = Hub::default();
        let set = |id: &str, state: &str| {
            let status = json!({"record": {"id": id, "state": state}});
            hub.set_status("b", id.to_owned(), status);
        };
        let state = || hub.lock().agents.get_state("b");
        set("", "blocked");
        set("jobs/a", "working");
        assert_eq!(state(), "waiting");
        assert!(hub.records("b").job_working);
        hub.remove_status("b", &["jobs/a".to_owned()]);
        assert_eq!(state(), "waiting");
        assert!(!hub.records("b").job_working);

        set("", "working");
        set("jobs/b", "done");
        assert_eq!(state(), "working");
        hub.set_records("b", vec![json!({"id": "jobs/c", "state": "working"})]);
        assert_eq!(state(), "idle");
        hub.forget_block("b");
        assert!(!hub.records("b").job_working);
    }

    #[test]
    fn an_inbox_is_announced_to_its_own_reader_only() {
        let hub = Hub::default();
        let mut readers = Vec::new();
        for (tab, agent, sub) in [
            (Some("p"), None, None),
            (Some("q"), None, None),
            (None, Some("p"), None),
            (None, None, Some("p")),
        ] {
            let (stream, reader) = UnixStream::pair().unwrap();
            readers.push(reader);
            hub.lock().subscribers.push(Subscriber {
                connection: 0,
                topics: vec![topic::INBOX.to_owned()],
                master: None,
                tab: tab.map(str::to_owned),
                agent: agent.map(str::to_owned),
                sub: sub.map(str::to_owned),
                stream,
            });
        }
        assert!(!hub.send_to_master("p", notification::INBOX_AVAILABLE, json!({})));
        assert!(hub.masters().is_empty());
        for (target, count) in [
            (InboxTarget::Tab("p".to_owned()), 1),
            (InboxTarget::Agent("p".to_owned()), 2),
            (InboxTarget::Sub("p".to_owned()), 3),
        ] {
            assert!(hub.announce(&target, count));
        }
        assert!(!hub.announce(&InboxTarget::Sub("q".to_owned()), 1));
        drop(hub);
        let heard: Vec<Option<InboxAvailable>> = readers
            .iter_mut()
            .map(|reader| {
                let mut line = String::new();
                reader.read_to_string(&mut line).unwrap();
                serde_json::from_str::<Message>(line.trim_end())
                    .ok()?
                    .params()
            })
            .collect();
        let named = |count, tab, agent, sub| {
            let some = |set: bool| set.then(|| "p".to_owned());
            Some(InboxAvailable {
                count,
                tab: some(tab),
                agent: some(agent),
                sub: some(sub),
            })
        };
        assert_eq!(
            heard,
            [
                named(1, true, false, false),
                None,
                named(2, false, true, false),
                named(3, false, false, true)
            ]
        );
    }
}
