//! The client side of the core's socket (§12.7). Every call is short and optional: a core that
//! is down, slow or of another protocol major is treated as absent, and the caller goes on with
//! intents and the overlay.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use rexomp_proto::rpc::{
    AgentReport, ClientHello, CoreStatus, Hello, HelloResult, MasterRegister, Message, Subscribe,
    Version, method,
};
use rexomp_store::clock::SystemClock;
use rexomp_store::paths::StateDir;

use crate::core::CoreProcess;

/// Connecting gives up after this (§5.1).
const CONNECT: Duration = Duration::from_millis(50);
/// A reply this late is no reply.
const REPLY: Duration = Duration::from_millis(500);
const RESTART: Duration = Duration::from_secs(3);
const RETRY: Duration = Duration::from_millis(50);
const BOOT: Duration = Duration::from_secs(2);

pub struct CoreLink {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
    next_id: u64,
}

impl CoreLink {
    /// Connects and says hello; `None` when there is no compatible core.
    pub fn connect(dir: &StateDir, client: ClientHello) -> Option<CoreLink> {
        let socket = dir.socket();
        let (link, major, version) = Self::hello_at(&socket, client.clone())?;
        if !CoreProcess::is_older(major, &version) || CoreProcess::running(dir).is_none() {
            return (major == Version::CURRENT.major).then_some(link);
        }
        drop(link);
        let _ = CoreProcess::stop(dir, RESTART);
        if let Ok(exe) = CoreProcess::binary() {
            let _ = CoreProcess::autostart(dir, &exe, &SystemClock);
        }
        let start = Instant::now();
        std::iter::repeat_with(|| {
            std::thread::sleep(RETRY);
            Self::hello_at(&socket, client.clone())
        })
        .take_while(|_| start.elapsed() < BOOT)
        .flatten()
        .find(|(_, major, version)| !CoreProcess::is_older(*major, version))
        .or_else(|| Self::hello_at(&socket, client))
        .and_then(|(link, major, _)| (major == Version::CURRENT.major).then_some(link))
    }

    pub fn connect_at(socket: &Path, client: ClientHello) -> Option<CoreLink> {
        Self::hello_at(socket, client)
            .and_then(|(link, major, _)| (major == Version::CURRENT.major).then_some(link))
    }

    fn hello_at(socket: &Path, client: ClientHello) -> Option<(CoreLink, u32, String)> {
        let stream = UnixStream::connect(socket).ok()?;
        stream.set_write_timeout(Some(CONNECT)).ok()?;
        stream.set_read_timeout(Some(REPLY)).ok()?;
        let reader = BufReader::new(stream.try_clone().ok()?);
        let mut link = CoreLink {
            stream,
            reader,
            next_id: 1,
        };
        let hello: HelloResult = link.call(
            method::HELLO,
            Hello {
                protocol: Version::CURRENT,
                client,
            },
        )?;
        Some((link, hello.protocol.major, hello.core_version))
    }

    pub fn call<T: for<'de> serde::Deserialize<'de>>(
        &mut self,
        method: &str,
        params: impl serde::Serialize,
    ) -> Option<T> {
        let id = self.next_id;
        self.next_id += 1;
        self.stream
            .write_all(Message::request(id, method, params).line().as_bytes())
            .ok()?;
        loop {
            let message = self.read()?;
            if message.id == Some(id) {
                return message.result();
            }
        }
    }

    pub fn notify(&mut self, method: &str, params: impl serde::Serialize) -> bool {
        self.stream
            .write_all(Message::notification(method, params).line().as_bytes())
            .is_ok()
    }

    /// The next message from the core, within the reply timeout.
    pub fn read(&mut self) -> Option<Message> {
        let mut line = String::new();
        match self.reader.read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => serde_json::from_str(&line).ok(),
        }
    }

    /// The next message within `timeout`: `Ok(None)` on timeout, `Err(())` once the core is gone.
    #[allow(clippy::result_unit_err)]
    pub fn next(&mut self, timeout: Duration) -> Result<Option<Message>, ()> {
        self.stream
            .set_read_timeout(Some(timeout))
            .map_err(|_| ())?;
        let mut line = String::new();
        match self.reader.read_line(&mut line) {
            Ok(0) => Err(()),
            Ok(_) => Ok(serde_json::from_str(&line).ok()),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                Ok(None)
            }
            Err(_) => Err(()),
        }
    }

    /// Waits for notifications without a deadline (subscribers).
    pub fn subscribe(mut self, topics: &[&str], master: Option<String>) -> Option<CoreLink> {
        let _: serde_json::Value = self.call(
            method::SUBSCRIBE,
            Subscribe {
                topics: topics.iter().map(|t| (*t).to_owned()).collect(),
                master,
                tab: None,
            },
        )?;
        self.stream.set_read_timeout(None).ok()?;
        Some(self)
    }
}

pub struct Core;

impl Core {
    fn hello(kind: &str) -> ClientHello {
        let var = |key: &str| std::env::var(key).ok().filter(|value| !value.is_empty());
        ClientHello {
            kind: kind.to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            role: rexomp_domain::naming::role_from_env(var("REXOMP_ROLE")),
            block: var("REX_BLOCK"),
        }
    }

    /// `intents.kick`: apply now. `false` when no core listens. Never waits for the core, so
    /// it never restarts an older one either: the handshakes that wait do (§5.1).
    pub fn kick(dir: &StateDir) -> bool {
        let line = Message::notification(method::INTENTS_KICK, ()).line();
        UnixStream::connect(dir.socket()).is_ok_and(|mut stream| {
            stream.set_write_timeout(Some(CONNECT)).is_ok()
                && stream.write_all(line.as_bytes()).is_ok()
        })
    }

    pub fn status(dir: &StateDir) -> Option<CoreStatus> {
        CoreLink::connect(dir, Self::hello("cli"))?.call(method::CORE_STATUS, ())
    }

    /// The agents' last reports and Rex program states, by block (`agent.status`).
    pub fn agent_status(dir: &StateDir) -> Option<serde_json::Value> {
        CoreLink::connect(dir, Self::hello("cli"))?.call(method::AGENT_STATUS, ())
    }

    pub fn get_agent_state(agents: &serde_json::Value, block: &str) -> &'static str {
        let agent = agents["reports"][block]["state"]
            .as_str()
            .unwrap_or_default();
        let rex = agents["statuses"][block]["record"]["state"]
            .as_str()
            .unwrap_or_default();
        if agent == "waiting" || rex == "blocked" || rex == "question" {
            "waiting"
        } else if agent == "working" || rex == "working" {
            "working"
        } else {
            "idle"
        }
    }

    pub fn register_master(dir: &StateDir, register: MasterRegister) -> bool {
        CoreLink::connect(dir, Self::hello("ext"))
            .is_some_and(|mut link| link.notify(method::MASTER_REGISTER, register))
    }

    pub fn report(dir: &StateDir, report: AgentReport) -> bool {
        CoreLink::connect(dir, Self::hello("ext"))
            .is_some_and(|mut link| link.notify(method::AGENT_REPORT, report))
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixListener;

    use rexomp_proto::rpc::{Message, method};
    use rexomp_store::paths::StateDir;

    use super::Core;

    #[test]
    fn a_kick_is_sent_without_waiting_for_a_core_that_does_not_answer() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("state"));
        assert!(!Core::kick(&dir), "no core listens");
        std::fs::create_dir_all(dir.path()).unwrap();
        let listener = UnixListener::bind(dir.socket()).unwrap();
        assert!(
            Core::kick(&dir),
            "sent before the core accepted or answered"
        );
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        let message: Message = serde_json::from_str(&line).unwrap();
        assert_eq!(message.method.as_deref(), Some(method::INTENTS_KICK));
        assert_eq!(message.id, None);
    }
}
