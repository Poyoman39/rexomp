//! What the programs that run an agent without an extension share (`_proxy`, `_codex`, `_agy`): the
//! pane's identity, its inbox, the core's wake-ups and the state reports.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use rexomp_client::rpc::CoreLink;
use rexomp_core::session::Session;
use rexomp_proto::rpc::{
    AgentReport, ClientHello, MasterRegister, Subscribe, method, notification, topic,
};
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;
use serde::Serialize;

use super::master::MasterCli;
use super::shared::Shared;

pub(super) const SWEEP: Duration = Duration::from_secs(15);

/// The agent pane this process runs in.
#[derive(Clone)]
pub(super) struct Pane {
    pub(super) dir: StateDir,
    pub(super) block: String,
    pub(super) role: String,
    pub(super) slug: Option<String>,
}

impl Pane {
    /// `None` outside a Rex block or without a state dir: nothing to report to or deliver from.
    pub(super) fn from_env(role: &str) -> Option<Pane> {
        let var = |key: &str| std::env::var(key).ok().filter(|value| !value.is_empty());
        Some(Pane {
            dir: Shared::state_dir().ok()?,
            block: var("REX_BLOCK")?,
            role: role.to_owned(),
            slug: var("REXOMP_SLUG"),
        })
    }

    pub(super) fn hello(&self) -> ClientHello {
        ClientHello {
            kind: "ext".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            role: Some(self.role.clone()),
            block: Some(self.block.clone()),
        }
    }

    pub(super) fn report(&self) -> AgentReport {
        AgentReport {
            block: self.block.clone(),
            role: Some(self.role.clone()),
            slug: self.slug.clone(),
            ..AgentReport::default()
        }
    }

    /// The session file, as an extension reports it: to the core, or recorded when it is down.
    pub(super) fn register(&self, session: &Session, transcript: &Path, log: impl Fn(&str)) {
        let file = Some(transcript.display().to_string());
        let recorded = match self.role.as_str() {
            "master" => self.record(
                session,
                method::MASTER_REGISTER,
                &MasterRegister {
                    id: self.block.clone(),
                    block: self.block.clone(),
                    pid: std::process::id(),
                    session_file: file,
                },
            ),
            "rexomp_tab" => self.record(
                session,
                method::AGENT_REPORT,
                &AgentReport {
                    transcript: file,
                    ..self.report()
                },
            ),
            _ => Ok(()),
        };
        if let Err(error) = recorded {
            log(&error);
        }
        self.report_idle();
    }

    fn record(
        &self,
        session: &Session,
        method: &str,
        params: &impl Serialize,
    ) -> Result<(), String> {
        if self.notify(method, params) {
            return Ok(());
        }
        serde_json::to_string(params)
            .map_err(|error| error.to_string())
            .and_then(|params| {
                let ctx = session.ctx().map_err(|failure| failure.message)?;
                MasterCli::ext(&ctx, method, &params)
                    .map(drop)
                    .map_err(|failure| failure.message)
            })
            .map_err(|error| format!("{method}: {error}"))
    }

    pub(super) fn report_idle(&self) {
        let idle = AgentReport {
            state: Some("idle".to_owned()),
            activity: Some(String::new()),
            ..self.report()
        };
        self.notify(method::AGENT_REPORT, &idle);
    }

    fn notify(&self, method: &str, params: &impl Serialize) -> bool {
        CoreLink::connect(&self.dir, self.hello())
            .is_some_and(|mut link| link.notify(method, params))
    }

    /// The inbox this pane delivers: a master the masters', a rexompTab its own, others none.
    pub(super) fn mailbox(&self) -> Option<Mailbox> {
        let target = match (self.role.as_str(), &self.slug) {
            ("master", _) => InboxTarget::Masters,
            ("rexomp_tab", Some(slug)) => InboxTarget::Tab(slug.clone()),
            _ => return None,
        };
        Some(Mailbox {
            memory: self.dir.memory(),
            dir: self.dir.clone(),
            target,
            block: self.block.clone(),
        })
    }

    /// Reports each state sent, in order, off the caller's thread.
    pub(super) fn reporter(&self) -> Sender<&'static str> {
        let (report, reports) = mpsc::channel::<&'static str>();
        let pane = self.clone();
        thread::spawn(move || {
            reports.iter().fold(None, |link: Option<CoreLink>, state| {
                let params = AgentReport {
                    state: Some(state.to_owned()),
                    ..pane.report()
                };
                link.or_else(|| CoreLink::connect(&pane.dir, pane.hello()))
                    .and_then(|mut link| link.notify(method::AGENT_REPORT, params).then_some(link))
            });
        });
        report
    }
}

/// The agent's TUI owns the terminal: a runner's problems go to `logs/<name>`.
pub(super) fn log(dir: &StateDir, name: &str, text: &str) {
    if let Ok(mut file) = rexomp_exec::open_capped_log(&dir.logs().join(name)) {
        let _ = writeln!(file, "{}: {text}", std::process::id());
    }
}

pub(super) struct Mailbox {
    pub(super) dir: StateDir,
    pub(super) target: InboxTarget,
    pub(super) block: String,
    memory: PathBuf,
}

impl Mailbox {
    /// The oldest waiting ping this block wins: its text and its id.
    pub(super) fn claim(&self) -> Option<(String, String)> {
        let tab = matches!(self.target, InboxTarget::Tab(_));
        Inbox::pending_in(&self.dir, &self.target)
            .ok()?
            .into_iter()
            .find_map(
                |id| match Inbox::claim_in(&self.dir, &self.target, &self.block, &id) {
                    Ok(Some(message)) => Some((message.ping_text(&self.memory, tab), id)),
                    Ok(None) => None,
                    Err(_) => {
                        self.release(&id);
                        None
                    }
                },
            )
    }

    pub(super) fn done(&self, id: &str) {
        let _ = Inbox::done_in(&self.dir, &self.target, &self.block, id);
    }

    pub(super) fn release(&self, id: &str) {
        let _ = Inbox::release_in(&self.dir, &self.target, &self.block, id);
    }

    /// Calls `wake` when the core announces a message for this inbox and at every sweep, on a
    /// thread, until it returns false. With the core down only the sweep remains.
    pub(super) fn listen(&self, hello: ClientHello, wake: impl Fn() -> bool + Send + 'static) {
        let dir = self.dir.clone();
        let subscribe = Subscribe {
            topics: vec![topic::INBOX.to_owned()],
            master: matches!(self.target, InboxTarget::Masters).then(|| self.block.clone()),
            tab: match &self.target {
                InboxTarget::Tab(slug) => Some(slug.clone()),
                InboxTarget::Masters => None,
            },
        };
        thread::spawn(move || {
            loop {
                let link = CoreLink::connect(&dir, hello.clone()).and_then(|mut link| {
                    link.call::<()>(method::SUBSCRIBE, &subscribe)
                        .map(|()| link)
                });
                match link {
                    Some(link) => {
                        // The core may announce a message before it answers, which `call` skips.
                        if !wake() || !Self::wait_for_pings(link, subscribe.tab.as_deref(), &wake) {
                            return;
                        }
                    }
                    None => thread::sleep(SWEEP),
                }
                if !wake() {
                    return;
                }
            }
        });
    }

    /// False once nobody listens to the wake-ups any more, true when the core is gone.
    fn wait_for_pings(mut link: CoreLink, tab: Option<&str>, wake: &impl Fn() -> bool) -> bool {
        loop {
            let due = match link.next(SWEEP) {
                Ok(Some(message)) => {
                    message.method.as_deref() == Some(notification::INBOX_AVAILABLE)
                        && message
                            .params
                            .as_ref()
                            .and_then(|params| params.get("tab"))
                            .and_then(serde_json::Value::as_str)
                            == tab
                }
                Ok(None) => true,
                Err(_) => return true,
            };
            if due && !wake() {
                return false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc;
    use std::time::Duration;

    use rexomp_proto::rpc::{HelloResult, Message, Subscribe, Version, method, notification};
    use rexomp_store::paths::StateDir;

    use super::Pane;

    #[test]
    fn the_core_wakes_the_reader_of_an_inbox() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        let listener = UnixListener::bind(dir.socket()).unwrap();
        let pane = Pane {
            dir,
            block: "b".to_owned(),
            role: "master".to_owned(),
            slug: None,
        };
        let (wake, woken) = mpsc::channel();
        pane.mailbox()
            .unwrap()
            .listen(pane.hello(), move || wake.send(()).is_ok());

        let (mut core, _) = listener.accept().unwrap();
        let mut lines = BufReader::new(core.try_clone().unwrap()).lines();
        let mut next =
            || -> Message { serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap() };
        let hello = HelloResult {
            protocol: Version::CURRENT,
            core_version: env!("CARGO_PKG_VERSION").to_owned(),
            project: String::new(),
        };
        let answer = Message::reply(next().id.unwrap(), hello);
        core.write_all(answer.line().as_bytes()).unwrap();
        let request = next();
        assert_eq!(request.method.as_deref(), Some(method::SUBSCRIBE));
        let subscribe: Subscribe = request.params().unwrap();
        assert_eq!(subscribe.master.as_deref(), Some("b"));
        let answer = Message::reply(request.id.unwrap(), ());
        core.write_all(answer.line().as_bytes()).unwrap();
        let wakes = || woken.recv_timeout(Duration::from_secs(10)).is_ok();
        assert!(wakes(), "what the core announced before it answered");
        let ping = Message::notification(notification::INBOX_AVAILABLE, ());
        core.write_all(ping.line().as_bytes()).unwrap();
        assert!(wakes());
    }
}
