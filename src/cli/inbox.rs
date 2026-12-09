//! `rexomp debug inbox …`: post pings and deliver them like a master's extension does, to
//! exercise exactly-once delivery without omp (§6.4).

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use clap::Subcommand;
use rexomp_client::rpc::{Core, CoreLink};
use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_proto::rpc::{ClientHello, MasterRegister, notification, topic};
use rexomp_store::clock::Millis;
use rexomp_store::clock::SystemClock;
use rexomp_store::inbox::{Inbox, marker};
use rexomp_store::paths::StateDir;

use super::shared::Shared;

/// Without a core, how often a deliverer looks at `inbox/new/`.
const POLL: Duration = Duration::from_secs(1);
/// With a core, the backstop for a missed `inbox.available` (§6.4).
const SWEEP: Duration = Duration::from_secs(15);

#[derive(Subcommand)]
pub enum InboxCommand {
    /// Post a ping into inbox/new/.
    Post {
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
    },
    /// Pending, claimed and done counts.
    Ls,
    /// Deliver pings as master ID: claim, append the marker to FILE (its "transcript"), done.
    Deliver {
        #[arg(long)]
        master: String,
        #[arg(long)]
        transcript: PathBuf,
        /// Keep delivering: register with the core, subscribe, and sweep.
        #[arg(long)]
        watch: bool,
    },
}

pub struct InboxDebug;

impl InboxDebug {
    pub fn run(command: InboxCommand) -> ExitCode {
        let dir = match Shared::state_dir() {
            Ok(dir) => dir,
            Err(error) => return Shared::fail(error),
        };
        match command {
            InboxCommand::Post { text } => {
                let message = InboxMessage {
                    id: OpId::next(SystemClock.millis(), fastrand::u128(..), None).to_string(),
                    kind: MessageKind::Item,
                    from: "debug".to_owned(),
                    text: text.join(" "),
                    reference: None,
                };
                match Inbox::post(&dir, &message) {
                    Ok(_) => {
                        println!("{}", message.id);
                        ExitCode::SUCCESS
                    }
                    Err(error) => Shared::fail(error),
                }
            }
            InboxCommand::Ls => {
                let pending = Inbox::pending(&dir).unwrap_or_default().len();
                println!("new      {pending}");
                for master in Inbox::claimers(&dir).unwrap_or_default() {
                    let claimed = Inbox::claimed_by(&dir, &master).unwrap_or_default().len();
                    println!("claimed  {claimed}  {master}");
                }
                let done = Inbox::done_count(&dir).unwrap_or_default();
                println!("done     {done}");
                ExitCode::SUCCESS
            }
            InboxCommand::Deliver {
                master,
                transcript,
                watch,
            } => {
                if !watch {
                    return match Self::deliver(&dir, &master, &transcript) {
                        Ok(count) => {
                            println!("delivered {count}");
                            ExitCode::SUCCESS
                        }
                        Err(error) => Shared::fail(error),
                    };
                }
                Self::watch(&dir, &master, &transcript)
            }
        }
    }

    fn deliver(dir: &StateDir, master: &str, transcript: &PathBuf) -> Result<usize, String> {
        Inbox::deliver(dir, master, |message| {
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(transcript)
                .map_err(|error| error.to_string())?;
            writeln!(file, "{} {}", marker(&message.id), message.text)
                .map_err(|error| error.to_string())?;
            file.sync_data().map_err(|error| error.to_string())
        })
        .map_err(|error| error.to_string())
    }

    /// Like the extension: deliver on `inbox.available` and every sweep; poll while the core is down.
    fn watch(dir: &StateDir, master: &str, transcript: &PathBuf) -> ExitCode {
        let register = || MasterRegister {
            id: master.to_owned(),
            block: master.to_owned(),
            pid: std::process::id(),
            omp_session_file: Some(transcript.display().to_string()),
        };
        let hello = || ClientHello {
            kind: "ext".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            role: Some("master".to_owned()),
            block: Some(master.to_owned()),
        };
        loop {
            let link = Core::register_master(dir, register())
                .then(|| CoreLink::connect(dir, hello()))
                .flatten()
                .and_then(|link| link.subscribe(&[topic::INBOX], Some(master.to_owned())));
            let Some(mut link) = link else {
                if let Err(error) = Self::deliver(dir, master, transcript) {
                    eprintln!("{error}");
                }
                thread::sleep(POLL);
                continue;
            };
            loop {
                if let Err(error) = Self::deliver(dir, master, transcript) {
                    eprintln!("{error}");
                }
                match link.next(SWEEP) {
                    Ok(Some(message))
                        if message.method.as_deref() == Some(notification::INBOX_AVAILABLE) => {}
                    Ok(_) => {}
                    Err(error) => {
                        eprintln!("core link: {error}");
                        break;
                    }
                }
            }
        }
    }
}
