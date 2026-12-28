//! What the programs that run an agent without an extension share (`_proxy`, `_codex`): the pane's
//! identity, its inbox, the core's wake-ups and the state reports.

use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use rexomp_client::rpc::CoreLink;
use rexomp_proto::rpc::{AgentReport, ClientHello, Subscribe, method, notification, topic};
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;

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
                    link.call::<serde_json::Value>(method::SUBSCRIBE, &subscribe)
                        .map(|_| link)
                });
                match link {
                    Some(link) => {
                        if !Self::wait_for_pings(link, subscribe.tab.as_deref(), &wake) {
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
