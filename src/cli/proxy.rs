mod terminal;

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use rexomp_client::rpc::CoreLink;
use rexomp_proto::rpc::{AgentReport, ClientHello, Subscribe, method, notification, topic};
use rexomp_pty::{Activity, Pty, Spec};
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;

use self::terminal::{Idle, Screen, typed};
use super::shared::Shared;

const SWEEP: Duration = Duration::from_secs(15);

#[derive(clap::Args)]
pub struct Args {
    #[arg(long)]
    role: String,
    #[arg(long, allow_hyphen_values = true)]
    message: Option<String>,
    #[arg(last = true, required = true)]
    argv: Vec<String>,
}

enum Event {
    Activity(Activity),
    Wake,
}

struct Mailbox {
    dir: StateDir,
    target: InboxTarget,
    block: String,
    memory: PathBuf,
}

impl Mailbox {
    fn claim(&self) -> Option<(String, String)> {
        let tab = matches!(self.target, InboxTarget::Tab(_));
        Inbox::pending_in(&self.dir, &self.target)
            .ok()?
            .into_iter()
            .find_map(
                |id| match Inbox::claim_in(&self.dir, &self.target, &self.block, &id) {
                    Ok(Some(message)) => Some((message.ping_text(&self.memory, tab), id)),
                    Ok(None) => None,
                    Err(_) => {
                        let _ = Inbox::release_in(&self.dir, &self.target, &self.block, &id);
                        None
                    }
                },
            )
    }

    fn finish(&self, id: &str, typed: bool) {
        let _ = if typed {
            Inbox::done_in(&self.dir, &self.target, &self.block, id)
        } else {
            Inbox::release_in(&self.dir, &self.target, &self.block, id)
        };
    }
}

struct Driver {
    screen: Screen,
    idle: Idle,
    first: Option<String>,
    mailbox: Option<Mailbox>,
    inject: Sender<Vec<u8>>,
    reports: Option<Sender<&'static str>>,
    reported: Option<&'static str>,
}

impl Driver {
    fn run(mut self, events: Receiver<Event>) {
        loop {
            let event = match self.idle.deadline() {
                Some(at) => {
                    match events.recv_timeout(at.saturating_duration_since(Instant::now())) {
                        Ok(event) => Some(event),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                None => match events.recv() {
                    Ok(event) => Some(event),
                    Err(_) => return,
                },
            };
            let now = Instant::now();
            let wake = match event {
                Some(Event::Activity(Activity::Output(bytes))) => {
                    let states = self.screen.feed(&bytes);
                    if self.idle.output(now, &states) {
                        self.report("working");
                    }
                    false
                }
                Some(Event::Activity(Activity::Key)) => {
                    self.idle.key(now);
                    false
                }
                Some(Event::Wake) => true,
                None => false,
            };
            let fresh = self.idle.announce(now);
            if fresh {
                self.report("idle");
            }
            if (fresh || wake) && self.idle.ready(now) && self.type_next() {
                self.idle.spend();
                self.report("working");
            }
        }
    }

    fn type_next(&mut self) -> bool {
        if let Some(text) = self.first.take() {
            return self.type_text(&text);
        }
        let Some((text, id)) = self.mailbox.as_ref().and_then(Mailbox::claim) else {
            return false;
        };
        let typed = self.type_text(&text);
        if let Some(mailbox) = &self.mailbox {
            mailbox.finish(&id, typed);
        }
        typed
    }

    fn type_text(&self, text: &str) -> bool {
        self.inject.send(typed(text, self.screen.paste)).is_ok()
    }

    fn report(&mut self, state: &'static str) {
        if self.reported == Some(state) {
            return;
        }
        self.reported = Some(state);
        if let Some(reports) = &self.reports {
            let _ = reports.send(state);
        }
    }
}

pub fn run(args: Args) -> ExitCode {
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => return Shared::fail(format!("current dir: {error}")),
    };
    let var = |key: &str| std::env::var(key).ok().filter(|value| !value.is_empty());
    let dir = Shared::state_dir().ok();
    let block = var("REX_BLOCK");
    let slug = var("REXOMP_SLUG");
    let target = match (args.role.as_str(), &slug) {
        ("master", _) => Some(InboxTarget::Masters),
        ("rexomp_tab", Some(slug)) => Some(InboxTarget::Tab(slug.clone())),
        _ => None,
    };
    let (events, received) = mpsc::channel();
    let (inject, typing) = mpsc::channel();
    let (activity, observed) = mpsc::channel();
    forward(observed, events.clone());
    let link = dir.clone().zip(block.clone());
    let hello = |block: &str| ClientHello {
        kind: "ext".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        pid: std::process::id(),
        role: Some(args.role.clone()),
        block: Some(block.to_owned()),
    };
    let reports = link.as_ref().map(|(dir, block)| {
        reporter(
            dir.clone(),
            hello(block),
            AgentReport {
                block: block.clone(),
                role: Some(args.role.clone()),
                slug: slug.clone(),
                ..AgentReport::default()
            },
        )
    });
    let mailbox = link.zip(target).map(|((dir, block), target)| {
        listen(
            dir.clone(),
            hello(&block),
            Subscribe {
                topics: vec![topic::INBOX.to_owned()],
                master: matches!(target, InboxTarget::Masters).then(|| block.clone()),
                tab: match &target {
                    InboxTarget::Tab(slug) => Some(slug.clone()),
                    InboxTarget::Masters => None,
                },
            },
            events.clone(),
        );
        Mailbox {
            memory: dir.memory(),
            dir,
            target,
            block,
        }
    });
    drop(events);
    let driver = Driver {
        screen: Screen::new(),
        idle: Idle::new(Instant::now()),
        first: args.message,
        mailbox,
        inject,
        reports,
        reported: None,
    };
    thread::spawn(move || driver.run(received));
    let spec = Spec {
        argv: &args.argv,
        cwd: &cwd,
        env: &[],
        log: Path::new("/dev/null"),
        owner: None,
        watch: None,
        interactive: true,
        inject: Some(typing),
        activity: Some(activity),
    };
    match Pty::run(spec, |_| {}) {
        Ok(outcome) => ExitCode::from(u8::try_from(outcome.code).unwrap_or(1)),
        Err(error) => Shared::fail(format!("cannot run {}: {error}", args.argv.join(" "))),
    }
}

fn forward(observed: Receiver<Activity>, events: Sender<Event>) {
    thread::spawn(move || {
        observed
            .iter()
            .try_for_each(|activity| events.send(Event::Activity(activity)))
            .ok();
    });
}

fn reporter(dir: StateDir, hello: ClientHello, base: AgentReport) -> Sender<&'static str> {
    let (report, reports) = mpsc::channel::<&'static str>();
    thread::spawn(move || {
        reports.iter().fold(None, |link: Option<CoreLink>, state| {
            let params = AgentReport {
                state: Some(state.to_owned()),
                ..base.clone()
            };
            link.or_else(|| CoreLink::connect(&dir, hello.clone()))
                .and_then(|mut link| link.notify(method::AGENT_REPORT, params).then_some(link))
        });
    });
    report
}

fn listen(dir: StateDir, hello: ClientHello, subscribe: Subscribe, events: Sender<Event>) {
    thread::spawn(move || {
        loop {
            let link = CoreLink::connect(&dir, hello.clone()).and_then(|mut link| {
                link.call::<serde_json::Value>(method::SUBSCRIBE, &subscribe)
                    .map(|_| link)
            });
            match link {
                Some(link) => {
                    if !wait_for_pings(link, subscribe.tab.as_deref(), &events) {
                        return;
                    }
                }
                None => thread::sleep(SWEEP),
            }
            if events.send(Event::Wake).is_err() {
                return;
            }
        }
    });
}

fn wait_for_pings(mut link: CoreLink, tab: Option<&str>, events: &Sender<Event>) -> bool {
    loop {
        let wake = match link.next(SWEEP) {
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
        if wake && events.send(Event::Wake).is_err() {
            return false;
        }
    }
}
