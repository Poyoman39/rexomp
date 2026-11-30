mod assistant;
mod button;
mod config;
mod first_start;
mod git;
mod github;
mod notion;
mod persona;
mod plugin;
mod preview;
mod project;
mod prompt;
mod rex;
mod screensaver;
mod session;
mod setup;
mod startup;
mod tasks;
mod ticket;
mod todo;
mod ui;
mod update;
mod whats_new;
mod work;
mod worktree;
mod zed;

use clap::{Parser, Subcommand};
use std::error::Error;
use std::process::{Command, ExitCode};

type Result<T, E = Box<dyn Error>> = std::result::Result<T, E>;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    #[command(about = "Show the issues and the worktrees")]
    Preview,
    #[command(about = "Manage worktrees")]
    Worktree {
        #[command(subcommand)]
        action: WorktreeAction,
    },
    #[command(about = "Print the director's omp agent address")]
    Report,
    #[command(
        about = "Let an agent set up Notion (or Slack with `setup slack`) and write the config"
    )]
    Setup {
        #[arg(value_parser = ["slack"])]
        target: Option<String>,
    },
    #[command(about = "Show a live summary of the work in this worktree")]
    Status,
    #[command(about = "Print what is wrong with this Rexomp session, if anything")]
    Doctor,
    #[command(about = "Set the director up again in this pane, when it was closed")]
    Repair,
    #[command(about = "Remove the links to worktree tabs closed outside Rexomp")]
    Clean,
    #[command(
        about = "Update rexomp to the latest release now",
        visible_alias = "upgrade"
    )]
    Update,
    #[command(about = "Read and update the Notion ticket of this worktree")]
    Ticket {
        #[command(subcommand)]
        action: TicketAction,
    },
    #[command(about = "Start this worktree's project or print its url")]
    Project {
        #[command(subcommand)]
        action: ProjectAction,
    },
}

#[derive(Subcommand)]
enum ProjectAction {
    #[command(about = "Run the project in a Project pane and wait until its port answers")]
    Start,
    #[command(about = "Print the url of this worktree's project")]
    Open,
}

#[derive(Subcommand)]
enum TicketAction {
    #[command(about = "Print the ticket's properties and its finish workflow as JSON")]
    Show,
    #[command(about = "Set one property to a Notion API value, after a confirmation")]
    Set {
        property: String,
        value: String,
        #[arg(long, help = "Write without asking: the user already confirmed")]
        yes: bool,
    },
    #[command(about = "Check the required properties, then apply the finish workflow")]
    Finish {
        #[arg(long, help = "Write without asking: the user already confirmed")]
        yes: bool,
    },
    #[command(about = "Post a comment on the ticket, after a confirmation")]
    Comment {
        #[arg(required = true)]
        text: Vec<String>,
        #[arg(long, help = "Post without asking: the user already confirmed")]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum WorktreeAction {
    #[command(about = "Create a worktree on a new branch and open it in a new tab")]
    New {
        branch: String,
        #[arg(long, help = "First message for the new tab's omp")]
        task: Option<String>,
        #[arg(long, help = "Notion ticket URL of this work")]
        ticket: Option<String>,
        #[arg(long, help = "Apply the ticket's start workflow without asking")]
        yes: bool,
        #[arg(
            long,
            help = "Prepared by the assistant: no Notion write, the agent never commits"
        )]
        prepare: bool,
    },
}

fn run(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|error| format!("{program}: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

fn execute(action: Option<Action>) -> Result<()> {
    let config = config::load()?;
    persona::select(config.as_ref().and_then(|config| config.persona.as_ref()));
    let editor = config
        .as_ref()
        .map_or_else(|| "zed".to_owned(), config::Config::editor);
    let zed_tasks = config
        .as_ref()
        .and_then(|config| config.worktree.as_ref()?.init.as_ref()?.zed_tasks.clone());
    let tasks = config
        .as_ref()
        .and_then(|config| config.worktree.as_ref()?.tasks.clone());
    config::tune(config.as_ref());
    let assistant = config.as_ref().and_then(|config| config.assistant.clone());
    let max_prepared = config::tuning().assistant.max_prepared;
    let config_found = config.is_some();
    let theme = button::Theme::from_config(config.as_ref().and_then(|config| config.ui.as_ref()));
    let idle_minutes = config::tuning().screensaver.idle_minutes;
    let github = config.as_ref().and_then(|config| config.github.clone());
    let notion = config.and_then(|config| config.notion);
    let active = notion.as_ref().filter(|notion| !notion.is_off());
    let notion_required =
        || active.ok_or("No Notion settings for this project in the Rexomp config");
    match action {
        None => startup::run(config_found),
        Some(Action::Preview) => preview::run(
            notion,
            github,
            zed_tasks,
            editor,
            theme,
            assistant,
            idle_minutes,
        ),
        Some(Action::Status) => work::run(editor, tasks, theme, idle_minutes),
        Some(Action::Worktree {
            action:
                WorktreeAction::New {
                    branch,
                    task,
                    ticket,
                    yes,
                    prepare,
                },
        }) => {
            if prepare && worktree::prepared_count()? >= max_prepared {
                return Err(format!(
                    "{max_prepared} prepared worktrees already exist (assistant.max_prepared): list this one as pending"
                )
                .into());
            }
            let plan = ticket
                .as_deref()
                .zip(active)
                .filter(|_| !prepare)
                .map(|(url, notion)| ticket::start_plan(notion, url))
                .transpose()?
                .flatten();
            let approved = plan
                .as_ref()
                .map(|plan| prompt::approve(&plan.question(), yes))
                .transpose()?
                .unwrap_or(false);
            worktree::new(&worktree::Request {
                branch: &branch,
                zed_tasks: zed_tasks.as_deref(),
                task: task.as_deref(),
                ticket: ticket.as_deref(),
                prepare,
                existing: false,
            })?;
            match (plan, active) {
                (Some(plan), Some(notion)) if approved => {
                    println!("{}", ticket::apply(notion, &plan)?)
                }
                (Some(_), _) => println!("Nothing written."),
                _ => {}
            }
            Ok(())
        }
        Some(Action::Ticket { action }) => match action {
            TicketAction::Show => ticket::show(notion_required()?),
            TicketAction::Set {
                property,
                value,
                yes,
            } => ticket::set(notion_required()?, &property, &value, yes),
            TicketAction::Finish { yes } => ticket::finish(notion_required()?, yes),
            TicketAction::Comment { text, yes } => {
                ticket::comment(notion_required()?, &text.join(" "), yes)
            }
        },
        Some(Action::Report) => {
            println!(
                "agent://{}",
                rex::foreground_pid(&rex::director()?.ok_or(rex::NO_DIRECTOR)?.block_id)?
            );
            Ok(())
        }
        Some(Action::Setup { target }) => setup::run(target.is_some()),
        Some(Action::Doctor) => startup::doctor(),
        Some(Action::Repair) => startup::run(config_found),
        Some(Action::Clean) => startup::clean(),
        Some(Action::Update) => update::now(),
        Some(Action::Project { action }) => match action {
            ProjectAction::Start => project::start(),
            ProjectAction::Open => project::open(),
        },
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if !matches!(
        cli.action,
        Some(Action::Preview | Action::Status | Action::Update)
    ) {
        update::run();
    }
    execute(cli.action).map_or_else(
        |error| {
            eprintln!("rexomp: {error}");
            ExitCode::FAILURE
        },
        |()| ExitCode::SUCCESS,
    )
}
