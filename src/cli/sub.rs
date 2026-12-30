//! `rexomp sub`: hands work to an agent of any harness, in a detached Rex block, and `_sub`, what
//! that block runs. The core follows its work and pings its caller; nothing here waits, but `wait`.

mod caller;
mod title;

use std::fs;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use rexomp_agent::prompt::Role;
use rexomp_agent::{AgentKind, Start};
use rexomp_client::agent::{AgentChoice, AgentSource};
use rexomp_client::layout::LayoutExec;
use rexomp_client::lifecycle::message::MessageCommand;
use rexomp_client::lifecycle::{Console, Ctx, Failure};
use rexomp_client::rpc::{Core, CoreLink};
use rexomp_config::{SubagentDef, SubagentUse, Subagents};
use rexomp_core::session::Session;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::ops::Op;
use rexomp_domain::state::{State, Sub, SubStatus};
use rexomp_proto::rpc::{ClientHello, topic};
use rexomp_store::inbox::InboxTarget;
use rexomp_store::overlay::Overlay;
use rexomp_tui::text;

use self::caller::Caller;
use self::title::Title;
use super::attachments::Attachments;
use super::lifecycle::Terminal;
use super::mailbox::{self, SWEEP};
use super::master::{Launch, SubLaunch};
use super::sandbox::{LIMITED, RIGHTS_ENV, Sandbox, SubRights};
use super::shared::Shared;

const TASK: &str = "task.md";
/// The definition's `prompt` when it started: a later change of the config is not for it.
const INSTRUCTIONS: &str = "instructions.md";
const LOG: &str = "sub.log";
const ID_LENGTH: usize = 4;
/// Between two tries to reach a core that is starting.
const RECONNECT: Duration = Duration::from_secs(1);

/// Hand work to a subagent, an agent of any harness defined in `[subagents.<name>]`; its answer
/// comes back as a ping.
#[derive(clap::Args)]
#[command(
    override_usage = "rexomp sub <NAME> [--title \"<TITLE>\"] \"<TASK>\"   (or the task on stdin)\n       rexomp sub <COMMAND>"
)]
pub struct Args {
    #[command(subcommand)]
    command: SubCommand,
}

#[derive(clap::Subcommand)]
enum SubCommand {
    /// Ask a subagent for more, whether it works, is done or was closed; the text comes from the
    /// arguments or stdin.
    Send { id: String, text: Vec<String> },
    /// Show a subagent's pane beside its caller.
    Show { id: String },
    /// Take a subagent's pane off the screen; it goes on working.
    Hide { id: String },
    /// Move a subagent's pane to its own tab.
    Open { id: String },
    /// Stop a subagent and close its pane; `send` reopens it.
    Stop { id: String },
    /// List this project's subagents.
    Ls {
        #[arg(long)]
        json: bool,
    },
    /// For scripts: wait until a subagent ends and print its answer; exits 1 without an answer.
    Wait { id: String },
    #[command(external_subcommand)]
    Start(Vec<String>),
}

pub fn run(args: Args) -> ExitCode {
    with_session(|session, ctx| {
        let console = &mut Terminal;
        let done = match args.command {
            SubCommand::Start(words) => SubCli::start(session, ctx, words, console),
            SubCommand::Send { id, text } => SubCli::send(session, ctx, &id, text, console),
            SubCommand::Show { id } => SubCli::show(ctx, &id),
            SubCommand::Hide { id } => SubCli::hide(ctx, &id),
            SubCommand::Open { id } => SubCli::open_tab(ctx, &id),
            SubCommand::Stop { id } => SubCli::stop(ctx, &id, console),
            SubCommand::Ls { json } => SubCli::ls(ctx, json, console),
            SubCommand::Wait { id } => return SubCli::wait(ctx, &id, console),
        };
        done.map(|()| ExitCode::SUCCESS)
    })
}

/// `_sub <id>`: becomes the subagent.
pub fn launch(id: &str) -> ExitCode {
    with_session(|session, ctx| {
        let failure = match SubCli::launch(session, ctx, id) {
            Err(failure) | Ok(failure) => failure,
        };
        // Its block closes with it, and what it printed too.
        mailbox::log(ctx.dir, LOG, &format!("{id}: {failure}"));
        Err(failure)
    })
}

fn with_session(run: impl FnOnce(&Session, &Ctx<'_>) -> Result<ExitCode, Failure>) -> ExitCode {
    let result = Shared::session().and_then(|session| {
        let ctx = session.ctx()?;
        run(&session, &ctx)
    });
    result.unwrap_or_else(|failure| {
        eprintln!("rexomp: {failure}");
        ExitCode::from(failure.code)
    })
}

struct SubCli;

impl SubCli {
    fn start(
        session: &Session,
        ctx: &Ctx<'_>,
        words: Vec<String>,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        let state = Self::state(ctx)?;
        let caller = Caller::of(ctx, &state)?;
        let mut words = words.into_iter();
        let name = words.next().unwrap_or_default();
        let subagents = session.config.subagents();
        let def = Self::definition(&subagents, &name, caller.settings_role())?;
        let (title, words) = Title::take(words.collect())?;
        let task = Attachments::hand_over(ctx.dir, Self::text(words)?)?;
        let kind = AgentKind::parse(&def.agent)
            .map_err(|error| Failure::new(1, format!("`subagents.{name}.agent`: {error}")))?;
        Self::check_installed(kind, format!("subagents.{name}.agent"))?;
        Self::check_room(&state, &caller.block)?;
        let rex_session = ctx.session_of(&caller.block)?;
        let sub = Sub {
            id: Self::new_id(ctx, &state)?,
            name,
            title: Some(Title::of(title.as_deref(), &task)),
            caller: caller.record(),
            agent: kind.name().to_owned(),
            model: def.model.clone(),
            effort: def.effort.clone(),
            write: def.write,
            cwd: caller.cwd.display().to_string(),
            rex_session,
            block: None,
            status: SubStatus::Starting,
            session: None,
            transcript: None,
            started_at: ctx.now(),
            resumed_at: None,
            ended_at: None,
            answer: None,
        };
        let opened = Self::write_task(ctx, &sub.id, &task, def.prompt.as_deref())
            .and_then(|()| Self::check_rights(session, ctx, &state, &sub, kind))
            .and_then(|()| Self::open(ctx, &sub, None));
        if let Err(failure) = opened {
            Self::forget(ctx, &sub.id);
            return Err(failure);
        }
        Self::show_panel(session, ctx, &sub);
        let answer = if caller.gets_pings() {
            "a ping brings its answer, end your turn meanwhile".to_owned()
        } else {
            let file = ctx.dir.sub(&sub.id).join("answer.md");
            format!("its answer will be in {}", file.display())
        };
        console.out(&format!("started {}: {answer}", sub.label()));
        Ok(())
    }

    /// The definition of `name` for a caller of this settings `role`, none being the user in a
    /// shell.
    fn definition<'a>(
        subagents: &'a Subagents,
        name: &str,
        role: Option<&str>,
    ) -> Result<&'a SubagentDef, Failure> {
        let usage = role.map_or(subagents.usage, |role| subagents.usage_for(role));
        if usage == SubagentUse::Off {
            let refusal = match role.filter(|_| !subagents.by_role.is_empty()) {
                None => "subagents are off: `rexomp config set subagents.use prefer`".to_owned(),
                Some(role) => format!(
                    "subagents are off for the role `{role}`: `subagents.use_by_role.{role}` turns them on"
                ),
            };
            return Err(Failure::new(1, refusal));
        }
        let known: Vec<&str> = match role {
            Some(role) => subagents.visible(role).map(|(name, _)| name).collect(),
            None => subagents
                .defs
                .iter()
                .filter(|(_, def)| def.enabled)
                .map(|(name, _)| name.as_str())
                .collect(),
        };
        let refusal = match (subagents.defs.get(name), role) {
            (Some(def), Some(role)) if def.enabled && !def.allows(role) => format!(
                "the subagent `{name}` is not for the role `{role}`: `subagents.{name}.roles` names only {}",
                def.roles.as_deref().unwrap_or_default().join(", ")
            ),
            (Some(def), _) if def.enabled => return Ok(def),
            (Some(_), _) => format!(
                "the subagent `{name}` is disabled: `rexomp config set subagents.{name}.enabled true`"
            ),
            (None, Some(role)) if known.is_empty() && subagents.defs.values().any(|def| def.enabled) => {
                format!("no subagent `{name}`, and none is for the role `{role}`: see `subagents.<name>.roles`")
            }
            (None, _) if known.is_empty() => {
                "no subagent is defined: add `[subagents.<name>]` with a `description` and an `agent` to the config".to_owned()
            }
            (None, _) => format!("no subagent `{name}`; the known ones: {}", known.join(", ")),
        };
        Err(Failure::new(1, refusal))
    }

    /// The arguments, else stdin.
    fn text(words: Vec<String>) -> Result<String, Failure> {
        let text = if !words.is_empty() {
            words.join(" ")
        } else if io::stdin().is_terminal() {
            String::new()
        } else {
            io::read_to_string(io::stdin())
                .map_err(|error| Failure::new(1, format!("reading stdin: {error}")))?
        };
        if text.trim().is_empty() {
            return Err(Failure::new(
                1,
                "nothing to hand over: pass the text, or give it on stdin",
            ));
        }
        Ok(text)
    }

    fn check_installed(kind: AgentKind, key: String) -> Result<(), Failure> {
        AgentChoice {
            kind,
            source: AgentSource::Key(key),
        }
        .if_installed()
        .map(drop)
    }

    fn check_room(state: &State, caller: &str) -> Result<(), Failure> {
        let running = state.running_subs(caller).count();
        if running >= Sub::MAX_RUNNING {
            return Err(Self::full(running));
        }
        Ok(())
    }

    fn full(running: usize) -> Failure {
        Failure::new(1, format!("{running} running, wait for a ping"))
    }

    fn check_rights(
        session: &Session,
        ctx: &Ctx<'_>,
        state: &State,
        sub: &Sub,
        kind: AgentKind,
    ) -> Result<(), Failure> {
        let rights = Self::rights(session, state, sub);
        Self::sandboxed(session, ctx, sub, &rights, kind, Vec::new()).map(drop)
    }

    fn rights(session: &Session, state: &State, sub: &Sub) -> SubRights {
        let codex_full = session.config.codex_sandbox() == "danger-full-access";
        SubRights::of(state, &sub.caller.block, sub.write, codex_full)
    }

    fn sandboxed(
        session: &Session,
        ctx: &Ctx<'_>,
        sub: &Sub,
        rights: &SubRights,
        kind: AgentKind,
        argv: Vec<String>,
    ) -> Result<Vec<String>, Failure> {
        let home = session
            .home
            .as_deref()
            .ok_or_else(|| Failure::new(1, "no home directory"))?;
        Sandbox {
            sub: &sub.id,
            cwd: Path::new(&sub.cwd),
            root: &ctx.root,
            state: ctx.dir,
            home,
        }
        .wrap(rights, kind, argv)
        .map_err(|refused| Failure::new(1, refused.to_string()))
    }

    /// An id no subagent has, with its folder made: two starts at once never share one.
    fn new_id(ctx: &Ctx<'_>, state: &State) -> Result<String, Failure> {
        let failed = |error: io::Error| Failure::new(1, format!("subs: {error}"));
        loop {
            let id: String = std::iter::repeat_with(|| fastrand::char('a'..='z'))
                .take(ID_LENGTH)
                .collect();
            if state.subs.contains_key(&id) {
                continue;
            }
            let folder = ctx.dir.sub(&id);
            folder
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .map_err(failed)?;
            match fs::create_dir(&folder) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                made => return made.map(|()| id).map_err(failed),
            }
        }
    }

    fn write_task(
        ctx: &Ctx<'_>,
        id: &str,
        task: &str,
        instructions: Option<&str>,
    ) -> Result<(), Failure> {
        let folder = ctx.dir.sub(id);
        fs::write(folder.join(TASK), task)
            .and_then(|()| {
                instructions.map_or(Ok(()), |text| fs::write(folder.join(INSTRUCTIONS), text))
            })
            .map_err(|error| Failure::new(1, format!("{}: {error}", folder.display())))
    }

    /// Records `sub` and opens its block. When that fails, the record is again what it was
    /// `before`: none for a new one.
    fn open(ctx: &Ctx<'_>, sub: &Sub, before: Option<&Sub>) -> Result<(), Failure> {
        let opened = Self::record_and_open(ctx, sub);
        if opened.is_ok() {
            Shared::nudge_core(ctx.dir);
            return Ok(());
        }
        let removed = Op::SubRemoved { id: sub.id.clone() };
        let undo = match before {
            None => vec![removed],
            // Refused: the former record is still there.
            Some(before) if !Self::is_recorded(ctx, sub).unwrap_or(true) => {
                vec![Op::SubBlockSet {
                    id: before.id.clone(),
                    block: None,
                }]
            }
            Some(before) => vec![
                removed,
                Op::SubStarted {
                    sub: Box::new(before.clone()),
                },
            ],
        };
        for op in undo {
            if let Err(error) = ctx.queue(op) {
                eprintln!("rexomp: warning: {error}");
            }
        }
        Core::kick(ctx.dir);
        opened
    }

    fn record_and_open(ctx: &Ctx<'_>, sub: &Sub) -> Result<(), Failure> {
        let refused = || Self::full(Sub::MAX_RUNNING);
        ctx.queue(Op::SubStarted {
            sub: Box::new(sub.clone()),
        })?;
        if !Self::is_recorded(ctx, sub)? {
            return Err(refused());
        }
        let title = sub.title.clone().unwrap_or_else(|| sub.label());
        let block = ctx.rex.block_new_detached(
            &sub.rex_session,
            Path::new(&sub.cwd),
            &ctx.pane_argv(&[], &["_sub", &sub.id]),
            &[],
            &format!("Subagent: {title}"),
        )?;
        let kept = ctx
            .queue(Op::SubBlockSet {
                id: sub.id.clone(),
                block: Some(block.clone()),
            })
            // A start queued at the same time may have taken the last place.
            .and_then(|()| Self::is_recorded(ctx, sub))
            .and_then(|recorded| if recorded { Ok(()) } else { Err(refused()) });
        if kept.is_err() {
            let _ = ctx.rex.block_close(&block);
        }
        kept
    }

    fn is_recorded(ctx: &Ctx<'_>, sub: &Sub) -> Result<bool, Failure> {
        Ok(Self::state(ctx)?
            .subs
            .get(&sub.id)
            .is_some_and(|recorded| recorded.started_at == sub.started_at))
    }

    fn forget(ctx: &Ctx<'_>, id: &str) {
        let _ = fs::remove_dir_all(ctx.dir.sub(id));
        if let Ok(inbox) = InboxTarget::Sub(id.to_owned()).root(ctx.dir) {
            let _ = fs::remove_dir_all(inbox);
        }
    }

    fn show_panel(session: &Session, ctx: &Ctx<'_>, sub: &Sub) {
        if let Err(failure) = super::dashboard::ensure_panel(session, ctx, &sub.caller.block) {
            eprintln!("rexomp: warning: no panel of subagents: {failure}");
        }
    }

    fn launch(session: &Session, ctx: &Ctx<'_>, id: &str) -> Result<Failure, Failure> {
        let state = Self::state(ctx)?;
        let sub = Self::find(&state, id)?;
        let kind = AgentKind::parse(&sub.agent).map_err(|error| Failure::new(1, error))?;
        let folder = ctx.dir.sub(id);
        let read = |name: &str| {
            fs::read_to_string(folder.join(name))
                .map_err(|error| Failure::new(1, format!("{}/{name}: {error}", folder.display())))
        };
        let instructions = if folder.join(INSTRUCTIONS).exists() {
            read(INSTRUCTIONS)?
        } else {
            String::new()
        };
        let task;
        let start = match Self::transcript(sub) {
            Some(session_file) => Start::Resume {
                session_file,
                message: None,
            },
            None => {
                task = read(TASK)?;
                Start::New {
                    message: Some(&task),
                }
            }
        };
        let rights = Self::rights(session, &state, sub);
        let argv = Launch::sub_argv(
            session,
            ctx,
            &SubLaunch {
                id,
                name: &sub.name,
                agent: kind,
                model: sub.model.as_deref(),
                effort: sub.effort.as_deref(),
                instructions: &instructions,
                rights: &rights,
            },
            start,
        )?;
        let argv = Self::sandboxed(session, ctx, sub, &rights, kind, argv)?;
        let mut vars = Launch::sub_vars(id);
        if rights.is_limited() {
            vars.push((RIGHTS_ENV, LIMITED.to_owned()));
        }
        Ok(Launch::exec(
            ctx,
            argv,
            Path::new(&sub.cwd),
            Role::Sub,
            &vars,
        ))
    }

    /// The session to resume; none before its first turn is written.
    fn transcript(sub: &Sub) -> Option<&str> {
        sub.transcript
            .as_deref()
            .filter(|file| Path::new(file).exists())
    }

    fn send(
        session: &Session,
        ctx: &Ctx<'_>,
        id: &str,
        words: Vec<String>,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        Caller::refuse_sub(ctx)?;
        let text = Attachments::hand_over(ctx.dir, Self::text(words)?)?;
        let state = Self::state(ctx)?;
        let sub = Self::find(&state, id)?;
        let post = || {
            MessageCommand::post(
                ctx.dir,
                ctx.now(),
                &InboxTarget::Sub(id.to_owned()),
                MessageKind::Tell,
                InboxMessage::CALLER.to_owned(),
                &text,
            )
        };
        let wake = |state: &State| {
            let sub = Self::find(state, id)?;
            if sub.status.is_running() {
                return Ok(None);
            }
            Self::wake(session, ctx, state, sub).map(Some)
        };
        let mut how = wake(&state)?;
        post()?;
        // It may have ended, and even closed, just before it could get the message.
        how = wake(&Self::state(ctx)?)?.or(how);
        Shared::nudge_core(ctx.dir);
        console.out(&format!(
            "{} {}: a ping brings its next answer",
            how.unwrap_or("sent to"),
            sub.label()
        ));
        Ok(())
    }

    /// Puts a finished subagent back to work, in its block or, once closed, in a new one.
    fn wake(
        session: &Session,
        ctx: &Ctx<'_>,
        state: &State,
        sub: &Sub,
    ) -> Result<&'static str, Failure> {
        if Self::open_block(ctx, sub).is_some() && Self::resume(ctx, sub)? {
            Self::show_panel(session, ctx, sub);
            return Ok("sent to");
        }
        let reopened = Self::reopen(session, ctx, state, sub)?;
        Self::show_panel(session, ctx, &reopened);
        Ok("reopened")
    }

    /// False when the core closed its block meanwhile.
    fn resume(ctx: &Ctx<'_>, sub: &Sub) -> Result<bool, Failure> {
        ctx.queue(Op::SubStatusSet {
            id: sub.id.clone(),
            status: SubStatus::Working,
            answer: None,
        })?;
        let state = Self::state(ctx)?;
        let now = Self::find(&state, &sub.id)?;
        if now.status.is_running() {
            return Ok(true);
        }
        if now.block.is_none() {
            return Ok(false);
        }
        Err(Self::full(state.running_subs(&sub.caller.block).count()))
    }

    /// Its harness, model, folder and session stay; its caller is now the one that asks.
    fn reopen(
        session: &Session,
        ctx: &Ctx<'_>,
        state: &State,
        before: &Sub,
    ) -> Result<Sub, Failure> {
        let caller = Caller::of(ctx, state)?;
        let kind = AgentKind::parse(&before.agent).map_err(|error| Failure::new(1, error))?;
        Self::check_installed(kind, format!("subagents.{}.agent", before.name))?;
        if !Path::new(&before.cwd).is_dir() {
            return Err(Failure::new(
                1,
                format!(
                    "{} cannot be reopened: its folder {} is gone",
                    before.label(),
                    before.cwd
                ),
            ));
        }
        Self::check_room(state, &caller.block)?;
        let sub = Sub {
            caller: caller.record(),
            rex_session: ctx.session_of(&caller.block)?,
            block: None,
            status: SubStatus::Starting,
            started_at: ctx.now(),
            resumed_at: None,
            ended_at: None,
            answer: None,
            ..before.clone()
        };
        Self::check_rights(session, ctx, state, &sub, kind)?;
        let before = Sub {
            block: None,
            ..before.clone()
        };
        Self::open(ctx, &sub, Some(&before))?;
        Ok(sub)
    }

    fn show(ctx: &Ctx<'_>, id: &str) -> Result<(), Failure> {
        let (block, anchor) = Self::placed(ctx, id)?;
        LayoutExec::show(ctx, &block, &anchor)
    }

    fn hide(ctx: &Ctx<'_>, id: &str) -> Result<(), Failure> {
        let (block, anchor) = Self::placed(ctx, id)?;
        LayoutExec::hide(ctx, &block, &anchor)
    }

    fn open_tab(ctx: &Ctx<'_>, id: &str) -> Result<(), Failure> {
        let (block, anchor) = Self::placed(ctx, id)?;
        LayoutExec::open_tab(ctx, &block, &anchor)
    }

    /// Its block and its caller's.
    fn placed(ctx: &Ctx<'_>, id: &str) -> Result<(String, String), Failure> {
        Caller::refuse_sub(ctx)?;
        let state = Self::state(ctx)?;
        let sub = Self::find(&state, id)?;
        let block = sub.block.clone().ok_or_else(|| {
            Failure::new(
                1,
                format!(
                    "{} is closed: `rexomp sub send {id} \"…\"` reopens it",
                    sub.label()
                ),
            )
        })?;
        Ok((block, sub.caller.block.clone()))
    }

    fn stop(ctx: &Ctx<'_>, id: &str, console: &mut dyn Console) -> Result<(), Failure> {
        Caller::refuse_sub(ctx)?;
        let state = Self::state(ctx)?;
        let sub = Self::find(&state, id)?;
        let what = if sub.status.is_running() {
            ctx.queue(Op::SubStatusSet {
                id: id.to_owned(),
                status: SubStatus::Stopped,
                answer: None,
            })?;
            "stopped"
        } else if let Some(block) = &sub.block {
            if Self::open_block(ctx, sub).is_some() {
                ctx.rex.block_close(block)?;
            }
            ctx.queue(Op::SubBlockSet {
                id: id.to_owned(),
                block: None,
            })?;
            "closed"
        } else {
            "already closed:"
        };
        Shared::nudge_core(ctx.dir);
        console.out(&format!("{what} {}", sub.label()));
        Ok(())
    }

    /// Its block, if Rex still has it: the core may have been down when it closed.
    fn open_block<'a>(ctx: &Ctx<'_>, sub: &'a Sub) -> Option<&'a str> {
        sub.block
            .as_deref()
            .filter(|block| ctx.rex.block_inspect(block).is_ok())
    }

    fn ls(ctx: &Ctx<'_>, json: bool, console: &mut dyn Console) -> Result<(), Failure> {
        let state = Self::state(ctx)?;
        let mut subs: Vec<&Sub> = state.subs.values().collect();
        subs.sort_by_key(|sub| sub.started_at);
        if json {
            let text = serde_json::to_string_pretty(&subs)
                .map_err(|error| Failure::new(1, error.to_string()))?;
            console.out(&text);
            return Ok(());
        }
        if subs.is_empty() {
            console.out("no subagents");
            return Ok(());
        }
        let known = |value: &Option<String>| value.clone().unwrap_or_else(|| "-".to_owned());
        let rows: Vec<[String; 8]> = std::iter::once(
            [
                "ID", "NAME", "STATUS", "AGENT", "MODEL", "EFFORT", "TIME", "TITLE",
            ]
            .map(str::to_owned),
        )
        .chain(subs.into_iter().map(|sub| {
            let end = sub.ended_at.unwrap_or_else(|| ctx.now());
            [
                sub.id.clone(),
                sub.name.clone(),
                format!("{:?}", sub.status).to_lowercase(),
                sub.agent.clone(),
                known(&sub.model),
                known(&sub.effort),
                Shared::age(end.saturating_sub(sub.turn_started_at())),
                known(&sub.title),
            ]
        }))
        .collect();
        let widths: Vec<usize> = (0..8)
            .map(|column| {
                rows.iter()
                    .map(|row| text::width(&row[column]))
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        for row in &rows {
            let line: String = row
                .iter()
                .zip(&widths)
                .map(|(cell, width)| format!("{}  ", text::fit(cell, *width, false)))
                .collect();
            console.out(line.trim_end());
        }
        Ok(())
    }

    fn wait(ctx: &Ctx<'_>, id: &str, console: &mut dyn Console) -> Result<ExitCode, Failure> {
        Caller::refuse_sub(ctx)?;
        loop {
            let hello = ClientHello {
                kind: "cli".to_owned(),
                version: env!("CARGO_PKG_VERSION").to_owned(),
                pid: std::process::id(),
                role: None,
                block: None,
            };
            let mut link = CoreLink::connect(ctx.dir, hello)
                .and_then(|link| link.subscribe(&[topic::STATE], None));
            // Read once subscribed, or its end could fall in between.
            loop {
                let state = Self::state(ctx)?;
                let sub = Self::find(&state, id)?;
                if !sub.status.is_running() {
                    return Self::ended(ctx, sub, console);
                }
                if !link.as_mut().is_some_and(|link| link.next(SWEEP).is_ok()) {
                    break;
                }
            }
            Shared::nudge_core(ctx.dir);
            thread::sleep(RECONNECT);
        }
    }

    fn ended(ctx: &Ctx<'_>, sub: &Sub, console: &mut dyn Console) -> Result<ExitCode, Failure> {
        if sub.status != SubStatus::Done {
            return Err(Failure::new(
                1,
                format!(
                    "{} ended without an answer: {}",
                    sub.label(),
                    format!("{:?}", sub.status).to_lowercase()
                ),
            ));
        }
        if let Some(answer) = &sub.answer {
            let file: PathBuf = ctx.dir.path().join(answer);
            let text = fs::read_to_string(&file)
                .map_err(|error| Failure::new(1, format!("{}: {error}", file.display())))?;
            console.out(text.trim_end());
        }
        Ok(ExitCode::SUCCESS)
    }

    fn state(ctx: &Ctx<'_>) -> Result<State, Failure> {
        Ok(Overlay::read_state(ctx.dir, ctx.kit)?.state)
    }

    fn find<'a>(state: &'a State, id: &str) -> Result<&'a Sub, Failure> {
        state
            .subs
            .get(id)
            .ok_or_else(|| Failure::new(1, format!("no subagent {id}: `rexomp sub ls` lists them")))
    }
}
