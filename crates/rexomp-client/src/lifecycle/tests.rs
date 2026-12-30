use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use rexomp_agent::AgentKind;
use rexomp_domain::ops::Op;
use rexomp_domain::ports::{Git, PrState, Rex};
use rexomp_domain::state::{AgentProcess, Link, PaneKind, RexompTabStatus, State};
use rexomp_domain::wrap::{WrapResult, WrapStep};
use rexomp_memory::Kit;
use rexomp_store::apply::Applier;
use rexomp_store::clock::{Millis, SystemClock};
use rexomp_store::intents::Intents;
use rexomp_store::overlay::Overlay;

use super::agent_tab::AgentTab;
use super::claim::Claim;
use super::fakes::{CLOCK, FakeGh, Lines, MASTER, Scratch};
use super::init::{Init, InitFiles};
use super::ls::LsCommand;
use super::rename::RenameCommand;
use super::respawn::RespawnCommand;
use super::restart::RestartCommand;
use super::spawn::{SpawnArgs, SpawnCommand};
use super::sync_main::SyncMainCommand;
use super::wrap::{WrapArgs, WrapCommand, WrapOutcome};
use super::{Ctx, Failure, TabFiles};
use crate::agent::{ModelFlags, StartSettings};
use crate::layout::LayoutExec;
use crate::pane::PaneSpec;

const SUMMARY: &str = "Result: success\n\nAdded the export.\n\nomp session: abc\n";

fn started(kind: AgentKind, flags: ModelFlags<'_>) -> StartSettings {
    StartSettings::named(kind, flags, Duration::ZERO)
}

fn spawn_args<'a>(
    slug: &'a str,
    brief: &'a std::path::Path,
    placement: &'a dyn Fn(&str, &str) -> PathBuf,
) -> SpawnArgs<'a> {
    SpawnArgs {
        slug,
        brief,
        branch: None,
        kind: None,
        title: None,
        start: started(AgentKind::Omp, ModelFlags::default()),
        issue: None,
        branch_template: "{slug}",
        location_policy: "sibling",
        placement,
        base: None,
        parent: false,
        yes: false,
        ready_worktree: false,
        worktree: true,
    }
}

fn spawn(scratch: &Scratch, slug: &str) -> Result<(), Failure> {
    let brief = scratch.brief("# Brief\n\nAdd a CSV export.\n");
    let base = scratch.base.clone();
    let placement = move |slug: &str, _: &str| base.join(format!("demo-{slug}"));
    SpawnCommand::run(
        &scratch.master(),
        &spawn_args(slug, &brief, &placement),
        &mut Lines::default(),
    )
}

fn state(scratch: &Scratch) -> State {
    Overlay::read(&scratch.dir, &Kit).unwrap().state
}

fn block_of(scratch: &Scratch, slug: &str) -> String {
    let state = state(scratch);
    state
        .rexomp_tabs
        .iter()
        .find(|w| w.slug == slug)
        .unwrap()
        .block
        .clone()
        .unwrap()
}

fn put_summary(ctx: &Ctx<'_>, slug: &str, text: &str) {
    let path = format!("summaries/{slug}.md");
    let base = crate::memory::MemoryClient::get(ctx.dir, &path, None)
        .map(|(rev, _)| rev)
        .unwrap_or_else(|_| "none".to_owned());
    crate::memory::MemoryClient::put(ctx.dir, &CLOCK, ctx.client.clone(), &path, &base, text)
        .unwrap();
}

/// The rexompTab committed and pushed: nothing unpushed, the tree clean.
fn commit_and_push(scratch: &Scratch, slug: &str) {
    scratch.git.with(|git| git.unpushed.remove(slug));
}

fn wrap(scratch: &Scratch, slug: &str, result: WrapResult) -> Result<WrapOutcome, Failure> {
    let block = block_of(scratch, slug);
    let args = WrapArgs {
        result: Some(result),
        slug: None,
    };
    WrapCommand::run(
        &scratch.rexomp_tab(slug, &block),
        &args,
        &mut Lines::default(),
    )
}

fn pings(scratch: &Scratch) -> usize {
    fs::read_dir(scratch.dir.inbox_new()).map_or(0, |entries| entries.count())
}

mod children;
mod commands;
mod master;
mod spawn;
mod wrap;
