//! `rexomp debug …`: tools to watch the store work. Not a stable interface.

use std::process::ExitCode;

use clap::Subcommand;
use rexomp_client::layout::LayoutExec;
use rexomp_client::lifecycle::{Ctx, Failure};

use super::shared::Shared;

/// [debug] Development tools, not a stable interface.
#[derive(clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: DebugCommand,
}

#[derive(Subcommand)]
enum DebugCommand {
    /// [debug] The layout planner on the current tab.
    Layout {
        #[command(subcommand)]
        command: LayoutDebug,
    },
}

#[derive(Subcommand)]
enum LayoutDebug {
    /// Print what opening each kind would do beside `anchor` (default `REX_BLOCK`).
    Plan { anchor: Option<String> },
}

pub fn run(args: Args) -> ExitCode {
    let DebugCommand::Layout {
        command: LayoutDebug::Plan { anchor },
    } = args.command;
    let result = Shared::session().and_then(|session| plan(&session.ctx()?, anchor));
    result.unwrap_or_else(|error| {
        eprintln!("rexomp: {}", error.message);
        ExitCode::from(error.code)
    })
}

fn plan(ctx: &Ctx<'_>, anchor: Option<String>) -> Result<ExitCode, Failure> {
    let anchor = anchor
        .or_else(|| ctx.env.rex_block.clone())
        .ok_or_else(|| Failure::new(1, "no REX_BLOCK"))?;
    for (what, ops) in LayoutExec::plan(ctx, &anchor)? {
        if ops.is_empty() {
            println!("{what}: nothing");
        }
        for op in ops {
            println!("{what}: {op:?}");
        }
    }
    Ok(ExitCode::SUCCESS)
}
