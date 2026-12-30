//! What the programs that run an agent without an extension share (`_codex`, `_agy`): the
//! pane's identity, its inbox, the core's wake-ups and the state reports.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use rexomp_agent::subagents::{CALLER_ENV, SUB_ENV};
use rexomp_client::rpc::{Core, CoreLink};
use rexomp_core::session::Session;
use rexomp_proto::rpc::{
    AgentReport, ClientHello, InboxAvailable, MasterRegister, Subscribe, method, notification,
    topic,
};
use rexomp_store::error::StoreError;
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;
use serde::Serialize;

use super::current_session::CurrentSession;
use super::master::MasterCli;
use super::shared::Shared;

pub(super) const SWEEP: Duration = Duration::from_secs(15);

/// Whose inboxes an agent delivers.
#[derive(Clone, Default)]
pub(super) struct Reader {
    pub(super) role: String,
    pub(super) block: String,
    pub(super) slug: Option<String>,
    pub(super) sub: Option<String>,
    /// It was told of subagents when it started.
    pub(super) is_caller: bool,
}

impl Reader {
    /// `None` outside a Rex block.
    pub(super) fn from_env(role: &str) -> Option<Reader> {
        let var = |key: &str| std::env::var(key).ok().filter(|value| !value.is_empty());
        Some(Reader {
            role: role.to_owned(),
            block: var("REX_BLOCK")?,
            slug: var("REXOMP_SLUG"),
            sub: var(SUB_ENV),
            is_caller: var(CALLER_ENV).is_some(),
        })
    }

    /// The masters' inbox is shared, so a master gets its subagents' answers in its block's own,
    /// like the agents that have no other. A subagent never reads its caller's.
    pub(super) fn inboxes(&self) -> Vec<InboxTarget> {
        let own = || {
            self.is_caller
                .then(|| InboxTarget::Agent(self.block.clone()))
        };
        match (self.role.as_str(), &self.slug, &self.sub) {
            ("sub", _, sub) => sub.clone().map(InboxTarget::Sub).into_iter().collect(),
            ("master", ..) => std::iter::once(InboxTarget::Masters).chain(own()).collect(),
            ("rexomp_tab", Some(slug), _) => vec![InboxTarget::Tab(slug.clone())],
            _ => own().into_iter().collect(),
        }
    }
}

/// The agent pane this process runs in.
#[derive(Clone)]
pub(super) struct Pane {
    pub(super) dir: StateDir,
    pub(super) reader: Reader,
}

impl Pane {
    /// `None` outside a Rex block or without a state dir: nothing to report to or deliver from.
    pub(super) fn from_env(role: &str) -> Option<Pane> {
        Some(Pane {
            dir: Shared::state_dir().ok()?,
            reader: Reader::from_env(role)?,
        })
    }

    pub(super) fn hello(&self) -> ClientHello {
        ClientHello {
            kind: "ext".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            role: Some(self.reader.role.clone()),
            block: Some(self.reader.block.clone()),
        }
    }

    pub(super) fn report(&self) -> AgentReport {
        AgentReport {
            block: self.reader.block.clone(),
            role: Some(self.reader.role.clone()),
            slug: self.reader.slug.clone(),
            ..AgentReport::default()
        }
    }

    /// What an extension reports when its session opens.
    pub(super) fn register(
        &self,
        session: &Session,
        id: &str,
        transcript: &Path,
        log: impl Fn(&str),
    ) {
        let current = CurrentSession {
            id: id.to_owned(),
            transcript: transcript.to_owned(),
        };
        self.record_session(session, &current, log);
        self.report_idle();
    }

    /// The session file: to the core, or recorded when it is down.
    pub(super) fn record_session(
        &self,
        session: &Session,
        current: &CurrentSession,
        log: impl Fn(&str),
    ) {
        let file = Some(current.transcript.display().to_string());
        let recorded = match self.reader.role.as_str() {
            "master" => self.record(
                session,
                method::MASTER_REGISTER,
                &MasterRegister {
                    id: self.reader.block.clone(),
                    block: self.reader.block.clone(),
                    pid: std::process::id(),
                    session_file: file,
                },
            ),
            "rexomp_tab" | "ask" | "setup" | "dashboard" | "trigger" => self.record(
                session,
                method::AGENT_REPORT,
                &AgentReport {
                    transcript: file,
                    ..self.report()
                },
            ),
            "sub" => self.record(
                session,
                method::AGENT_REPORT,
                &AgentReport {
                    transcript: file,
                    session: Some(current.id.clone()),
                    sub: self.reader.sub.clone(),
                    ..self.report()
                },
            ),
            _ => Ok(()),
        };
        if let Err(error) = recorded {
            log(&error);
        }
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

    /// Whether Rex says so, through the core: false without it.
    pub(super) fn is_idle(&self) -> bool {
        Core::agent_status(&self.dir)
            .is_some_and(|status| status.get_state(&self.reader.block) == "idle")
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

    /// The inboxes this pane delivers, `None` for an agent without one.
    pub(super) fn mailbox(&self) -> Option<Mailbox> {
        Some(self.any_mailbox()).filter(|mailbox| !mailbox.targets.is_empty())
    }

    /// Without inboxes for an agent that has none.
    pub(super) fn any_mailbox(&self) -> Mailbox {
        Mailbox {
            dir: self.dir.clone(),
            targets: self.reader.inboxes(),
            block: self.reader.block.clone(),
        }
    }
}

/// The agent's TUI owns the terminal: a runner's problems go to `logs/<name>`.
pub(super) fn log(dir: &StateDir, name: &str, text: &str) {
    if let Ok(mut file) = rexomp_exec::open_capped_log(&dir.logs().join(name)) {
        let _ = writeln!(file, "{}: {text}", std::process::id());
    }
}

/// An agent's inboxes, delivered as one. An id is in one of them only, and the others do nothing
/// for it.
pub(super) struct Mailbox {
    pub(super) dir: StateDir,
    pub(super) targets: Vec<InboxTarget>,
    pub(super) block: String,
}

impl Mailbox {
    /// The oldest waiting ping this block wins, inbox after inbox: its text and its id.
    pub(super) fn claim(&self) -> Option<(String, String)> {
        let memory = self.dir.memory();
        self.targets.iter().find_map(|target| {
            let tab = matches!(target, InboxTarget::Tab(_));
            Inbox::pending_in(&self.dir, target)
                .ok()?
                .into_iter()
                .find_map(
                    |id| match Inbox::claim_in(&self.dir, target, &self.block, &id) {
                        Ok(Some(message)) => Some((message.ping_text(&memory, tab), id)),
                        Ok(None) => None,
                        Err(_) => {
                            let _ = Inbox::release_in(&self.dir, target, &self.block, &id);
                            None
                        }
                    },
                )
        })
    }

    /// Runs `step` on each inbox, all of them even when one fails.
    fn each(
        &self,
        step: impl Fn(&InboxTarget) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        let mut all = Ok(());
        for target in &self.targets {
            all = all.and(step(target));
        }
        all
    }

    fn has_claimed(&self, target: &InboxTarget, id: &str) -> bool {
        Inbox::claimed_by_in(&self.dir, target, &self.block)
            .is_ok_and(|ids| ids.iter().any(|claimed| claimed == id))
    }

    /// Runs `step` on the inbox where this block claimed `id`.
    fn on_claimed(
        &self,
        id: &str,
        step: impl Fn(&StateDir, &InboxTarget, &str, &str) -> Result<(), StoreError>,
    ) -> Result<(), StoreError> {
        self.targets
            .iter()
            .find(|target| self.has_claimed(target, id))
            .map_or(Ok(()), |target| step(&self.dir, target, &self.block, id))
    }

    pub(super) fn done(&self, id: &str) -> Result<(), StoreError> {
        self.on_claimed(id, Inbox::done_in)
    }

    pub(super) fn hold(&self, id: &str) -> Result<(), StoreError> {
        self.on_claimed(id, Inbox::hold_in)
    }

    pub(super) fn release(&self, id: &str) {
        let _ = self.on_claimed(id, Inbox::release_in);
    }

    /// The turn of ping `id` started. It may be back in `new/` by then.
    pub(super) fn finish(&self, id: &str) {
        for target in &self.targets {
            let waits = Inbox::pending_in(&self.dir, target)
                .is_ok_and(|ids| ids.iter().any(|pending| pending == id));
            if waits {
                let _ = Inbox::claim_in(&self.dir, target, &self.block, id);
            }
        }
        let _ = self.done(id);
    }

    pub(super) fn claimed(&self) -> Vec<String> {
        self.targets
            .iter()
            .filter_map(|target| Inbox::claimed_by_in(&self.dir, target, &self.block).ok())
            .flatten()
            .collect()
    }

    pub(super) fn settle(&self, transcript: &Path) {
        let _ = self
            .each(|target| Inbox::settle_in(&self.dir, target, &self.block, transcript).map(drop));
    }

    pub(super) fn recover(&self, transcript: &Path) -> Result<(), StoreError> {
        self.each(|target| {
            Inbox::recover_in(&self.dir, target, &self.block, Some(transcript)).map(drop)
        })
    }

    pub(super) fn holds(&self) -> bool {
        self.targets
            .iter()
            .any(|target| Inbox::has_held(&self.dir, target, &self.block))
    }

    /// The texts of the held pings.
    pub(super) fn held(&self) -> Vec<String> {
        let memory = self.dir.memory();
        self.targets
            .iter()
            .flat_map(|target| {
                let tab = matches!(target, InboxTarget::Tab(_));
                Inbox::held_in(&self.dir, target, &self.block)
                    .unwrap_or_default()
                    .into_iter()
                    .map(move |message| (message, tab))
            })
            .map(|(message, tab)| message.ping_text(&memory, tab))
            .collect()
    }

    /// The held pings are in a turn; returns how many.
    pub(super) fn release_held(&self) -> Result<usize, StoreError> {
        self.targets
            .iter()
            .map(|target| Inbox::release_held_in(&self.dir, target, &self.block))
            .sum()
    }

    /// The folders that hold pings now.
    pub(super) fn held_dirs(&self) -> Vec<PathBuf> {
        self.targets
            .iter()
            .filter(|target| Inbox::has_held(&self.dir, target, &self.block))
            .filter_map(|target| Inbox::held_dir(&self.dir, target, &self.block).ok())
            .collect()
    }

    pub(super) fn is_delivery_requested(&self) -> bool {
        self.targets
            .iter()
            .any(|target| Inbox::is_delivery_requested(&self.dir, target, &self.block))
    }

    /// Whether the user asked to hand the held pings over; the request is used up.
    pub(super) fn take_delivery_request(&self) -> Result<bool, StoreError> {
        self.targets.iter().try_fold(false, |asked, target| {
            Inbox::take_delivery_request(&self.dir, target, &self.block).map(|one| asked | one)
        })
    }

    fn subscribe(&self) -> Subscribe {
        let mut subscribe = Subscribe {
            topics: vec![topic::INBOX.to_owned()],
            ..Subscribe::default()
        };
        for target in &self.targets {
            match target {
                InboxTarget::Masters => subscribe.master = Some(self.block.clone()),
                InboxTarget::Tab(slug) => subscribe.tab = Some(slug.clone()),
                InboxTarget::Agent(block) => subscribe.agent = Some(block.clone()),
                InboxTarget::Sub(id) => subscribe.sub = Some(id.clone()),
            }
        }
        subscribe
    }

    /// Calls `wake` when the core announces a message for this inbox and at every sweep, on a
    /// thread, until it returns false. With the core down only the sweep remains. Nothing without
    /// an inbox.
    pub(super) fn listen(&self, hello: ClientHello, wake: impl Fn() -> bool + Send + 'static) {
        if self.targets.is_empty() {
            return;
        }
        let dir = self.dir.clone();
        let subscribe = self.subscribe();
        thread::spawn(move || {
            loop {
                let link = CoreLink::connect(&dir, hello.clone()).and_then(|mut link| {
                    link.call::<()>(method::SUBSCRIBE, &subscribe)
                        .map(|()| link)
                });
                match link {
                    Some(link) => {
                        // The core may announce a message before it answers, which `call` skips.
                        if !wake() || !Self::wait_for_pings(link, &subscribe, &wake) {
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

    /// One that names no inbox is about the masters'.
    fn is_for(available: &InboxAvailable, subscribed: &Subscribe) -> bool {
        match (&available.tab, &available.agent, &available.sub) {
            (None, None, None) => subscribed.master.is_some(),
            (tab, agent, sub) => {
                (tab.is_some() && *tab == subscribed.tab)
                    || (agent.is_some() && *agent == subscribed.agent)
                    || (sub.is_some() && *sub == subscribed.sub)
            }
        }
    }

    /// False once nobody listens to the wake-ups any more, true when the core is gone.
    fn wait_for_pings(
        mut link: CoreLink,
        subscribed: &Subscribe,
        wake: &impl Fn() -> bool,
    ) -> bool {
        loop {
            let due = match link.next(SWEEP) {
                Ok(Some(message)) => {
                    message.method.as_deref() == Some(notification::INBOX_AVAILABLE)
                        && Self::is_for(&message.params().unwrap_or_default(), subscribed)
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

    use rexomp_proto::rpc::{
        HelloResult, InboxAvailable, Message, Subscribe, Version, method, notification,
    };
    use rexomp_store::paths::StateDir;

    use super::{InboxTarget, Pane, Reader};

    fn reader(role: &str, slug: Option<&str>, is_caller: bool) -> Reader {
        Reader {
            role: role.to_owned(),
            block: "b".to_owned(),
            slug: slug.map(str::to_owned),
            sub: (role == "sub").then(|| "s1".to_owned()),
            is_caller,
        }
    }

    #[test]
    fn only_an_agent_told_of_subagents_reads_its_blocks_inbox_and_a_sub_only_its_own() {
        let agent = || InboxTarget::Agent("b".to_owned());
        let tab = || InboxTarget::Tab("w".to_owned());
        assert_eq!(
            reader("master", None, false).inboxes(),
            [InboxTarget::Masters]
        );
        assert_eq!(
            reader("master", None, true).inboxes(),
            [InboxTarget::Masters, agent()]
        );
        for is_caller in [false, true] {
            assert_eq!(
                reader("rexomp_tab", Some("w"), is_caller).inboxes(),
                [tab()]
            );
            assert_eq!(
                reader("sub", Some("w"), is_caller).inboxes(),
                [InboxTarget::Sub("s1".to_owned())],
                "never its caller's"
            );
        }
        for role in ["ask", "trigger", "setup", "dashboard"] {
            assert_eq!(reader(role, None, false).inboxes(), []);
            assert_eq!(reader(role, None, true).inboxes(), [agent()]);
        }
    }

    #[test]
    fn the_core_wakes_the_reader_of_an_inbox() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path().join("s"));
        dir.create().unwrap();
        let listener = UnixListener::bind(dir.socket()).unwrap();
        let pane = Pane {
            dir,
            reader: reader("master", None, true),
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
        assert_eq!(subscribe.agent.as_deref(), Some("b"));
        let answer = Message::reply(request.id.unwrap(), ());
        core.write_all(answer.line().as_bytes()).unwrap();
        let wakes = || woken.recv_timeout(Duration::from_secs(10)).is_ok();
        assert!(wakes(), "what the core announced before it answered");
        let ping = Message::notification(notification::INBOX_AVAILABLE, ());
        core.write_all(ping.line().as_bytes()).unwrap();
        assert!(wakes());
        let answer = InboxAvailable {
            count: 1,
            agent: Some("b".to_owned()),
            ..InboxAvailable::default()
        };
        let ping = Message::notification(notification::INBOX_AVAILABLE, answer);
        core.write_all(ping.line().as_bytes()).unwrap();
        assert!(wakes(), "a subagent's answer");
    }
}
