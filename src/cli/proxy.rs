mod terminal;

use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Instant;

use rexomp_pty::{Activity, Pty, Spec};

use self::terminal::{Idle, Screen, typed};
use super::mailbox::{Mailbox, Pane};
use super::shared::Shared;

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
            if typed {
                mailbox.done(&id);
            } else {
                mailbox.release(&id);
            }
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
    let pane = Pane::from_env(&args.role);
    let (events, received) = mpsc::channel();
    let (inject, typing) = mpsc::channel();
    let (activity, observed) = mpsc::channel();
    forward(observed, events.clone());
    let reports = pane.as_ref().map(Pane::reporter);
    let mailbox = pane.and_then(|pane| {
        let mailbox = pane.mailbox()?;
        let events = events.clone();
        mailbox.listen(pane.hello(), move || events.send(Event::Wake).is_ok());
        Some(mailbox)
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
