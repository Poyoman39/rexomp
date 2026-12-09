use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use rexomp_domain::ports::{Git, PrState, Rex};
use rexomp_domain::state::{Link, PaneKind, RexompTabStatus, State};
use rexomp_domain::wrap::{WrapResult, WrapStep};
use rexomp_memory::Kit;
use rexomp_store::apply::Applier;
use rexomp_store::intents::Intents;
use rexomp_store::overlay::Overlay;

use super::agent_tab::AgentTab;
use super::fakes::{CLOCK, Lines, Scratch};
use super::init::{Init, InitFiles};
use super::ls::{CachedPr, LsCommand};
use super::rename::RenameCommand;
use super::respawn::RespawnCommand;
use super::spawn::{SpawnArgs, SpawnCommand};
use super::sync_main::SyncMainCommand;
use super::wrap::{WrapArgs, WrapCommand, WrapOutcome};
use super::{Ctx, Failure};

const SUMMARY: &str = "Result: success\n\nAdded the export.\n\nomp session: abc\n";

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
        model: None,
        issue: None,
        branch_template: "{slug}",
        location_policy: "sibling",
        placement,
        base: None,
        parent: false,
        yes: false,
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

#[test]
fn spawn_creates_the_worktree_tab_and_init_pane_and_records_them() {
    let scratch = Scratch::new().with_init("echo ready\n");
    let brief = scratch.brief("# Brief\n\nAdd a CSV export.\n");
    let base = scratch.base.clone();
    let placement = move |slug: &str, _: &str| base.join(format!("demo-{slug}"));
    SpawnCommand::run(
        &scratch.master(),
        &SpawnArgs {
            issue: Some("https://github.com/acme/demo/issues/7"),
            ..spawn_args("add-export", &brief, &placement)
        },
        &mut Lines::default(),
    )
    .unwrap();

    let worktree = scratch.worktree("add-export");
    assert!(worktree.is_dir());
    assert!(
        scratch
            .git
            .branch_exists(&scratch.root, "add-export")
            .unwrap()
    );
    let state = state(&scratch);
    let rexomp_tab = &state.rexomp_tabs[0];
    assert_eq!(
        (rexomp_tab.kind.as_str(), rexomp_tab.title.as_str()),
        ("Chore", "Add export")
    );
    assert_eq!(rexomp_tab.base, "origin/main");
    assert_eq!(
        rexomp_tab.links,
        vec![Link {
            source: "url".to_owned(),
            id: "https://github.com/acme/demo/issues/7".to_owned(),
            url: "https://github.com/acme/demo/issues/7".to_owned(),
            title: String::new(),
        }]
    );
    assert_eq!(rexomp_tab.status, RexompTabStatus::Active);
    let block = rexomp_tab.block.clone().unwrap();
    assert!(scratch.rex.alive(&block));
    assert_eq!(
        state.memory["briefs/add-export.md"],
        "# Brief\n\nAdd a CSV export.\n"
    );
    assert_eq!(
        state.project.as_ref().unwrap().root,
        scratch.root.display().to_string()
    );
    let init = state
        .panes
        .iter()
        .find(|pane| pane.kind == PaneKind::Init)
        .unwrap();
    assert_eq!(init.anchor, block);

    let opened = scratch.rex.opened.lock().unwrap();
    assert_eq!(opened[0].label, "[Chore] Add export");
    assert_eq!(opened[0].cwd, worktree);
    let argv = opened[0].argv.join(" ");
    assert!(
        argv.starts_with("env PATH=/usr/bin:/bin REXOMP_STATE="),
        "{argv}"
    );
    assert!(
        argv.ends_with("/usr/bin/true _run rexomp_tab add-export"),
        "{argv}"
    );
    assert!(
        opened[1]
            .argv
            .join(" ")
            .ends_with(&format!("_pane {}", init.pane_id))
    );
    let spec = crate::pane::PaneFiles::take(&scratch.dir, &init.pane_id).unwrap();
    assert!(spec.argv.join(" ").ends_with("_init-run add-export"));
    assert_eq!((spec.kind, spec.cwd), (PaneKind::Init, worktree));
    assert!(InitFiles::new(&scratch.master(), "add-export").exists());
}

#[test]
fn every_spawn_refusal_exits_1_and_creates_nothing() {
    let scratch = Scratch::new();
    spawn(&scratch, "busy").unwrap();
    // `busy`'s branch is checked out in its worktree.
    fs::create_dir(scratch.worktree("there")).unwrap();
    let pending = Intents::list(&scratch.dir).unwrap().len();
    let base = scratch.base.clone();
    let placement = move |slug: &str, _: &str| base.join(format!("demo-{slug}"));
    let brief = scratch.brief("# Brief\n\nx\n");
    let empty = scratch.base.join("empty.md");
    fs::write(&empty, "  \n").unwrap();

    let cases: Vec<(SpawnArgs<'_>, &str)> = vec![
        (spawn_args("Bad", &brief, &placement), "invalid slug"),
        (spawn_args("ok", &empty, &placement), "missing or empty"),
        (
            SpawnArgs {
                kind: Some("feature"),
                ..spawn_args("ok", &brief, &placement)
            },
            "invalid type",
        ),
        (
            SpawnArgs {
                branch: Some("bad..name"),
                ..spawn_args("ok", &brief, &placement)
            },
            "invalid branch",
        ),
        (spawn_args("busy", &brief, &placement), "already active"),
        (spawn_args("there", &brief, &placement), "already exists"),
        (
            SpawnArgs {
                branch: Some("busy"),
                ..spawn_args("ok", &brief, &placement)
            },
            "branch busy is already checked out in",
        ),
    ];
    for (args, expected) in cases {
        let error = SpawnCommand::run(&scratch.master(), &args, &mut Lines::default()).unwrap_err();
        assert_eq!(error.code, 1);
        assert!(
            error.message.contains(expected),
            "{} / {expected}",
            error.message
        );
    }
    let outside = SpawnCommand::run(
        &scratch.shell(),
        &spawn_args("ok", &brief, &placement),
        &mut Lines::default(),
    );
    assert!(outside.unwrap_err().message.contains("Rex pane"));
    assert_eq!(Intents::list(&scratch.dir).unwrap().len(), pending);
    assert!(!scratch.worktree("ok").exists());
    assert!(!scratch.git.branch_exists(&scratch.root, "ok").unwrap());
}

#[test]
fn an_agent_tab_is_a_window_that_records_nothing() {
    let scratch = Scratch::new();
    let windows = scratch.rex.view().windows.len();
    let args = ["_run-agent", "ask", "/s/asks/1.md"];

    AgentTab::open(&scratch.master(), "Ask: why", true, &[], &args).unwrap();
    AgentTab::open(&scratch.master(), "Dashboard", false, &[], &args).unwrap();

    let opened = scratch.rex.opened.lock().unwrap();
    let [asked, upgrade] = opened.as_slice() else {
        panic!("two terminals expected: {opened:?}");
    };
    assert!(asked.focus);
    assert!(!upgrade.focus);
    assert_eq!(asked.label, "Ask: why");
    assert_eq!(asked.cwd, scratch.root);
    assert!(
        asked
            .argv
            .ends_with(&["/usr/bin/true", "_run-agent", "ask", "/s/asks/1.md"].map(String::from))
    );
    assert_eq!(scratch.rex.view().windows.len(), windows + 2);
    assert!(scratch.rex.moved.lock().unwrap().is_empty());
    assert!(Intents::list(&scratch.dir).unwrap().is_empty());
}

#[test]
fn a_failed_tab_keeps_the_rexomp_tab_and_points_to_respawn() {
    let scratch = Scratch::new();
    let brief = scratch.brief("# B\n\nx\n");
    let base = scratch.base.clone();
    let placement = move |slug: &str, _: &str| base.join(format!("demo-{slug}"));
    *scratch.rex.no_windows.lock().unwrap() = true;
    let mut lines = Lines::default();
    SpawnCommand::run(
        &scratch.master(),
        &spawn_args("x", &brief, &placement),
        &mut lines,
    )
    .unwrap();
    assert!(lines.warn[0].contains("respawn x"), "{lines:?}");
    let rexomp_tab = &state(&scratch).rexomp_tabs[0];
    assert_eq!(
        (rexomp_tab.status, rexomp_tab.block.as_deref()),
        (RexompTabStatus::Active, None)
    );
    assert!(scratch.worktree("x").is_dir());

    // Rex down before any effect: refused, nothing created.
    *scratch.rex.down.lock().unwrap() = true;
    let error = SpawnCommand::run(
        &scratch.master(),
        &spawn_args("y", &brief, &placement),
        &mut Lines::default(),
    );
    assert!(error.is_err());
    assert!(!scratch.worktree("y").exists());
}

#[test]
fn wrap_refusals_change_nothing_and_send_no_ping() {
    let scratch = Scratch::new();
    spawn(&scratch, "w").unwrap();
    let block = block_of(&scratch, "w");
    let ctx = scratch.rexomp_tab("w", &block);
    let refused = |result: WrapResult| {
        let args = WrapArgs {
            result: Some(result),
            slug: None,
        };
        WrapCommand::run(&ctx, &args, &mut Lines::default()).unwrap_err()
    };
    let unchanged = |scratch: &Scratch| {
        let state = state(scratch);
        assert_eq!(state.rexomp_tabs[0].status, RexompTabStatus::Active);
        assert!(scratch.worktree("w").is_dir());
        assert!(scratch.rex.alive(&block));
        assert_eq!(pings(scratch), 0);
    };

    assert!(
        refused(WrapResult::Success)
            .message
            .contains("write summaries/w.md first")
    );
    put_summary(
        &ctx,
        "w",
        "Result: cancelled\n\nStopped.\n\nomp session: a\n",
    );
    assert!(
        refused(WrapResult::Success)
            .message
            .contains("says Result: cancelled")
    );
    put_summary(&ctx, "w", SUMMARY);
    scratch.gh.set(super::fakes::FakeGh::pr(PrState::Open));
    let open = refused(WrapResult::Success);
    assert_eq!(open.code, 2);
    assert!(open.message.contains("PR #9 is still open"));
    scratch.gh.set(super::fakes::FakeGh::pr(PrState::Closed));
    assert!(
        refused(WrapResult::Success)
            .message
            .contains("closed without merge")
    );
    scratch.gh.set(Ok(None));

    let worktree = scratch.worktree("w");
    scratch.git.with(|git| git.dirty.insert(worktree.clone()));
    let dirty = refused(WrapResult::Success);
    assert_eq!(dirty.code, 2);
    assert!(dirty.message.contains("?? dirty.txt"), "{}", dirty.message);
    scratch.git.with(|git| git.dirty.remove(&worktree));

    scratch.git.with(|git| {
        git.unpushed
            .insert("w".to_owned(), vec!["abc local only".to_owned()])
    });
    let unpushed = refused(WrapResult::Success);
    assert_eq!(unpushed.code, 2);
    assert!(
        unpushed.message.contains("1 unpushed commit"),
        "{}",
        unpushed.message
    );
    scratch.gh.set(super::fakes::FakeGh::timeout());
    assert!(
        refused(WrapResult::Success)
            .message
            .contains("could not confirm the PR is merged")
    );
    unchanged(&scratch);

    // A squash-merged PR leaves the branch's commits unpushed: gh's MERGED lets the wrap go on.
    scratch.gh.set(super::fakes::FakeGh::pr(PrState::Merged));
    let args = WrapArgs {
        result: Some(WrapResult::Success),
        slug: None,
    };
    assert_eq!(
        WrapCommand::run(&ctx, &args, &mut Lines::default()).unwrap(),
        WrapOutcome::Wrapped
    );
}

#[test]
fn a_wrap_from_elsewhere_needs_slug() {
    let scratch = Scratch::new();
    spawn(&scratch, "w").unwrap();
    let args = WrapArgs {
        result: Some(WrapResult::Cancelled),
        slug: None,
    };
    let error = WrapCommand::run(&scratch.shell(), &args, &mut Lines::default()).unwrap_err();
    assert!(error.message.contains("--slug"));
}

/// Spawn, work, push, wrap with the core down; then the core applies everything in order.
fn spawn_push_wrap(scratch: &Scratch) -> WrapOutcome {
    spawn(scratch, "w").unwrap();
    commit_and_push(scratch, "w");
    put_summary(&scratch.master(), "w", SUMMARY);
    // gh blackholed: the wrap warns and goes on, since nothing is unpushed.
    scratch.gh.set(super::fakes::FakeGh::timeout());
    wrap(scratch, "w", WrapResult::Success).unwrap()
}

fn assert_wrapped(scratch: &Scratch) {
    let state = state(scratch);
    let rexomp_tab = &state.rexomp_tabs[0];
    assert_eq!(rexomp_tab.status, RexompTabStatus::Wrapped);
    assert_eq!(rexomp_tab.result.as_deref(), Some("success"));
    assert_eq!(
        rexomp_tab.wrap.as_ref().unwrap().steps_done.len(),
        WrapStep::ALL.len()
    );
    assert!(!scratch.worktree("w").exists());
    assert!(!scratch.git.branch_exists(&scratch.root, "w").unwrap());
    assert!(state.memory.contains_key("summaries/w.md"));
    assert!(state.memory.contains_key("summaries/archive/w.brief.md"));
    assert!(!state.memory.contains_key("briefs/w.md"));
    assert_eq!(
        state.done.values().flat_map(|lines| lines.keys()).count(),
        1
    );
    let line = state.done.values().next().unwrap().get("w").unwrap();
    assert!(
        line.ends_with("w [Chore] W — success — summaries/w.md"),
        "{line}"
    );
    assert!(state.panes.is_empty());
    assert_eq!(pings(scratch), 1);
    assert!(!scratch.rex.alive(&rexomp_tab.block.clone().unwrap()));
}

/// A plugin whose hooks answer as told, recording each call.
struct Hooks {
    manifest: rexomp_plugin::manifest::Manifest,
    answer: fn(&str) -> Result<serde_json::Value, rexomp_plugin::api::PluginError>,
    calls: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl rexomp_plugin::api::Plugin for Hooks {
    fn manifest(&self) -> &rexomp_plugin::manifest::Manifest {
        &self.manifest
    }

    fn call(
        &self,
        method: &str,
        _: serde_json::Value,
        _: std::time::Duration,
    ) -> Result<serde_json::Value, rexomp_plugin::api::PluginError> {
        self.calls.lock().unwrap().push(method.to_owned());
        (self.answer)(method)
    }
}

fn with_hooks(
    answer: fn(&str) -> Result<serde_json::Value, rexomp_plugin::api::PluginError>,
) -> (Scratch, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let calls = std::sync::Arc::default();
    let manifest = rexomp_plugin::manifest::Manifest::parse(
        "name = \"tracker\"\nversion = \"1\"\napi = 1\ncommand = [\"x\"]\ncontributes = [\"hook\"]\nhooks = [\"pre_spawn\", \"post_spawn\", \"pre_wrap\", \"post_wrap\"]\n",
    )
    .unwrap();
    let plugin = Hooks {
        manifest,
        answer,
        calls: std::sync::Arc::clone(&calls),
    };
    (
        Scratch::new().with_plugins(vec![std::sync::Arc::new(plugin)]),
        calls,
    )
}

#[test]
fn a_pre_hook_veto_refuses_before_anything_changes() {
    let (scratch, _) = with_hooks(|method| match method {
        "hook/preSpawn" => Ok(serde_json::json!({ "veto": "no ticket", "guide": "link one" })),
        _ => Ok(serde_json::Value::Null),
    });
    let refused = spawn(&scratch, "w").unwrap_err();
    assert_eq!(refused.code, 1);
    assert!(
        refused
            .message
            .contains("spawn refused by tracker: no ticket\nlink one")
    );
    assert!(!scratch.worktree("w").exists());
    assert!(state(&scratch).rexomp_tabs.is_empty());

    let (scratch, _) = with_hooks(|method| match method {
        "hook/preWrap" => Ok(serde_json::json!({ "veto": "ticket not in review" })),
        _ => Ok(serde_json::Value::Null),
    });
    spawn(&scratch, "w").unwrap();
    commit_and_push(&scratch, "w");
    put_summary(&scratch.master(), "w", SUMMARY);
    scratch.gh.set(super::fakes::FakeGh::timeout());
    let refused = wrap(&scratch, "w", WrapResult::Success).unwrap_err();
    assert_eq!(refused.code, 2);
    assert!(refused.message.contains("ticket not in review"));
    assert!(scratch.worktree("w").exists());
    assert_eq!(pings(&scratch), 0);
}

#[test]
fn a_failed_post_wrap_hook_fails_its_step_and_every_other_step_runs() {
    let (scratch, calls) = with_hooks(|method| match method {
        "hook/postWrap" => Err(rexomp_plugin::api::PluginError::failed(
            "tracker",
            "status API down",
        )),
        _ => Ok(serde_json::Value::Null),
    });
    assert_eq!(
        spawn_push_wrap(&scratch),
        WrapOutcome::Partial(vec![WrapStep::Hooks])
    );
    assert_eq!(
        *calls.lock().unwrap(),
        [
            "hook/preSpawn",
            "hook/postSpawn",
            "hook/preWrap",
            "hook/postWrap"
        ]
    );
    assert_eq!(pings(&scratch), 1);
    assert!(!scratch.worktree("w").exists());
}

#[test]
fn two_rexomp_tabs_wrap_at_the_same_time() {
    let scratch = Scratch::new();
    for slug in ["a", "b"] {
        spawn(&scratch, slug).unwrap();
        commit_and_push(&scratch, slug);
        put_summary(&scratch.master(), slug, SUMMARY);
    }
    scratch.gh.set(super::fakes::FakeGh::timeout());
    // No lock serializes wraps (rexomp 0.16 parallel removals): both run at once.
    let outcomes: Vec<WrapOutcome> = std::thread::scope(|threads| {
        let runs: Vec<_> = ["a", "b"]
            .map(|slug| threads.spawn(|| wrap(&scratch, slug, WrapResult::Success).unwrap()))
            .into_iter()
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    assert_eq!(outcomes, [WrapOutcome::Wrapped, WrapOutcome::Wrapped]);
    let state = state(&scratch);
    assert!(
        state
            .rexomp_tabs
            .iter()
            .all(|w| w.status == RexompTabStatus::Wrapped)
    );
    assert_eq!(pings(&scratch), 2);
}

#[test]
fn spawn_and_wrap_work_with_the_core_down_and_apply_in_order() {
    let scratch = Scratch::new().with_init("true\n");
    assert_eq!(spawn_push_wrap(&scratch), WrapOutcome::Wrapped);
    assert_wrapped(&scratch);

    let overlay = state(&scratch);
    let drained = Applier::open(&scratch.dir, &CLOCK, &Kit)
        .unwrap()
        .drain()
        .unwrap();
    assert_eq!(drained.rejected, 0);
    assert!(Intents::list(&scratch.dir).unwrap().is_empty());
    assert_eq!(state(&scratch), overlay);
}

#[test]
fn a_wrap_interrupted_before_any_step_resumes_from_the_main_checkout() {
    let reference = Scratch::new();
    spawn_push_wrap(&reference);
    for (index, stop) in WrapStep::ALL.into_iter().enumerate() {
        let scratch = Scratch::new();
        spawn(&scratch, "w").unwrap();
        commit_and_push(&scratch, "w");
        put_summary(&scratch.master(), "w", SUMMARY);
        let block = block_of(&scratch, "w");
        let args = WrapArgs {
            result: Some(WrapResult::Success),
            slug: None,
        };
        let outcome = WrapCommand::run_until(
            &scratch.rexomp_tab("w", &block),
            &args,
            &mut Lines::default(),
            &mut |step| step != stop,
        );
        assert_eq!(outcome.unwrap(), WrapOutcome::Interrupted(stop));
        let status = state(&scratch).rexomp_tabs[0].status;
        assert_ne!(status, RexompTabStatus::Active, "stopped at {index}");

        // The rexompTab's pane and cwd are gone; resume from the main checkout.
        let resume = WrapArgs {
            result: None,
            slug: Some("w"),
        };
        let mut lines = Lines::default();
        let outcome = WrapCommand::run(&scratch.shell(), &resume, &mut lines).unwrap();
        assert_eq!(outcome, WrapOutcome::Wrapped, "{lines:?}");
        assert!(lines.out[0].starts_with("resuming the wrap of w (success)"));
        assert_wrapped(&scratch);
        let again = WrapCommand::run(&scratch.shell(), &resume, &mut Lines::default());
        assert!(again.unwrap_err().message.contains("already wrapped"));
    }
}

#[test]
fn a_wrap_whose_worktree_is_already_gone_finishes() {
    let scratch = Scratch::new();
    spawn(&scratch, "w").unwrap();
    commit_and_push(&scratch, "w");
    put_summary(&scratch.master(), "w", SUMMARY);
    fs::remove_dir_all(scratch.worktree("w")).unwrap();
    scratch.git.worktree_prune(&scratch.root).unwrap();
    let mut lines = Lines::default();
    let args = WrapArgs {
        result: Some(WrapResult::Success),
        slug: Some("w"),
    };
    assert_eq!(
        WrapCommand::run(&scratch.shell(), &args, &mut lines).unwrap(),
        WrapOutcome::Wrapped
    );
    assert!(lines.out.iter().any(|line| line.contains("already gone")));
    assert_wrapped(&scratch);
}

#[test]
fn a_half_removed_worktree_counts_as_gone_and_wraps() {
    let scratch = Scratch::new();
    spawn(&scratch, "w").unwrap();
    commit_and_push(&scratch, "w");
    put_summary(&scratch.master(), "w", SUMMARY);
    // git killed mid-removal: `.git` gone, ignored files left. Real git status would fail here.
    let worktree = scratch.worktree("w");
    fs::remove_file(worktree.join(".git")).unwrap();
    fs::create_dir_all(worktree.join("lemapp/node_modules/x")).unwrap();
    scratch.git.with(|git| git.dirty.insert(worktree.clone()));
    assert_eq!(
        wrap(&scratch, "w", WrapResult::Success).unwrap(),
        WrapOutcome::Wrapped
    );
    assert_wrapped(&scratch);
}

#[test]
fn the_ping_goes_out_before_the_worktree_is_touched() {
    let scratch = Scratch::new();
    spawn(&scratch, "w").unwrap();
    commit_and_push(&scratch, "w");
    put_summary(&scratch.master(), "w", SUMMARY);
    let block = block_of(&scratch, "w");
    let args = WrapArgs {
        result: Some(WrapResult::Success),
        slug: None,
    };
    let mut seen = Vec::new();
    WrapCommand::run_until(
        &scratch.rexomp_tab("w", &block),
        &args,
        &mut Lines::default(),
        &mut |step| {
            if step == WrapStep::Worktree {
                seen.push((pings(&scratch), scratch.worktree("w").join(".git").exists()));
            }
            true
        },
    )
    .unwrap();
    assert_eq!(seen, [(1, true)]);
}

#[test]
fn a_failed_worktree_removal_still_pings_and_a_later_wrap_finishes_it() {
    let scratch = Scratch::new();
    spawn(&scratch, "w").unwrap();
    commit_and_push(&scratch, "w");
    put_summary(&scratch.master(), "w", SUMMARY);
    let blocker = scratch.base.join(".rexomp-trash");
    fs::write(&blocker, "").unwrap();
    let outcome = wrap(&scratch, "w", WrapResult::Success).unwrap();
    assert_eq!(
        outcome,
        WrapOutcome::Partial(vec![WrapStep::Worktree, WrapStep::Branch])
    );
    assert_eq!(outcome.code(), 3);
    assert_eq!(pings(&scratch), 1);
    assert!(scratch.worktree("w").join(".git").exists());

    fs::remove_file(&blocker).unwrap();
    let args = WrapArgs {
        result: None,
        slug: Some("w"),
    };
    assert_eq!(
        WrapCommand::run(&scratch.shell(), &args, &mut Lines::default()).unwrap(),
        WrapOutcome::Wrapped
    );
    assert_wrapped(&scratch);
}

#[test]
fn respawn_refuses_live_inactive_and_gone_rexomp_tabs_and_reopens_the_others() {
    let scratch = Scratch::new();
    spawn(&scratch, "a").unwrap();
    spawn(&scratch, "b").unwrap();
    spawn(&scratch, "c").unwrap();
    let ctx = scratch.master();
    let slugs = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let mut lines = Lines::default();
    // a's pane is still open.
    assert!(!RespawnCommand::run(&ctx, &slugs(&["a"]), None, &mut lines).unwrap());
    assert!(lines.warn[0].contains("still open"));
    // b's pane closed: reopened, resumed.
    scratch.rex.block_close(&block_of(&scratch, "b")).unwrap();
    let old = block_of(&scratch, "b");
    assert!(RespawnCommand::run(&ctx, &slugs(&["b"]), None, &mut Lines::default()).unwrap());
    assert_ne!(block_of(&scratch, "b"), old);
    let last = scratch
        .rex
        .opened
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .argv
        .join(" ");
    assert!(last.ends_with("_run rexomp_tab b --respawn"), "{last}");
    // c's worktree is gone: refused with the wrap hint, and d is unknown; both reported.
    scratch.rex.block_close(&block_of(&scratch, "c")).unwrap();
    fs::remove_dir_all(scratch.worktree("c")).unwrap();
    let mut lines = Lines::default();
    assert!(!RespawnCommand::run(&ctx, &slugs(&["c", "d"]), None, &mut lines).unwrap());
    assert!(lines.warn[0].contains("wrap --slug c"));
    assert!(lines.warn[1].contains("no rexompTab d"));
}

#[test]
fn rename_only_from_a_rexomp_tab_pane() {
    let scratch = Scratch::new();
    spawn(&scratch, "w").unwrap();
    let error = RenameCommand::run(&scratch.master(), Some("fix"), None, &mut Lines::default())
        .unwrap_err();
    assert!(error.message.contains("rexompTab's pane"));
    let block = block_of(&scratch, "w");
    RenameCommand::run(
        &scratch.rexomp_tab("w", &block),
        Some("fix"),
        Some("login redirect"),
        &mut Lines::default(),
    )
    .unwrap();
    let rexomp_tab = &state(&scratch).rexomp_tabs[0];
    assert_eq!(
        (rexomp_tab.kind.as_str(), rexomp_tab.title.as_str()),
        ("Fix", "Login redirect")
    );
    assert_eq!(
        scratch.rex.renamed.lock().unwrap().last().unwrap().1,
        "[Fix] Login redirect"
    );
}

#[test]
fn ls_shows_panes_and_cached_prs() {
    let scratch = Scratch::new();
    spawn(&scratch, "a").unwrap();
    spawn(&scratch, "b").unwrap();
    scratch.rex.block_close(&block_of(&scratch, "b")).unwrap();
    let prs = BTreeMap::from([(
        "a".to_owned(),
        CachedPr {
            number: 3,
            state: PrState::Open,
        },
    )]);
    let mut lines = Lines::default();
    LsCommand::run(&scratch.master(), &prs, &mut lines).unwrap();
    assert!(lines.out[0].starts_with("SLUG  NAME"));
    assert!(
        lines.out[1].contains("alive") && lines.out[1].contains("#3 OPEN"),
        "{}",
        lines.out[1]
    );
    assert!(
        lines.out[2].contains("closed") && lines.out[2].contains(" - "),
        "{}",
        lines.out[2]
    );
}

#[test]
fn sync_main_fast_forwards_only_a_clean_default_branch() {
    let scratch = Scratch::new();
    let run = || SyncMainCommand::run(&scratch.shell(), &mut Lines::default()).unwrap();
    scratch.git.with(|git| {
        git.behind = true;
        git.root_dirty = true;
    });
    assert_eq!((run().result, run().reason.as_str()), ("skipped", "dirty"));
    scratch.git.with(|git| {
        git.root_dirty = false;
        git.head = "topic".to_owned();
    });
    assert_eq!(run().reason, "on topic, not main");
    scratch.git.with(|git| git.fetch_ok = false);
    assert_eq!(
        (run().result, run().reason.as_str()),
        ("failed", "fetch failed")
    );
    scratch.git.with(|git| {
        git.fetch_ok = true;
        git.head = "main".to_owned();
    });
    let report = run();
    assert_eq!(
        (report.result, report.reason.as_str()),
        ("ok", "fast-forwarded")
    );
    assert_ne!(report.old, report.new);
    assert_eq!(run().reason, "up to date");
    assert!(scratch.dir.path().join("sync-main.json").is_file());
}

#[test]
fn init_wait_reports_the_exit_and_reinit_refuses_what_it_cannot_restart() {
    let scratch = Scratch::new();
    spawn(&scratch, "w").unwrap();
    let block = block_of(&scratch, "w");
    let ctx = scratch.rexomp_tab("w", &block);
    let mut lines = Lines::default();
    assert_eq!(Init::wait(&ctx, "w", &mut lines).unwrap(), 0);
    assert_eq!(lines.out, ["rexomp: no init for demo"]);
    assert!(
        Init::restart(&ctx, "w", &mut Lines::default())
            .unwrap_err()
            .message
            .contains("no init for demo")
    );

    let scratch = Scratch::new().with_init("exit 3\n");
    spawn(&scratch, "w").unwrap();
    let block = block_of(&scratch, "w");
    let ctx = scratch.rexomp_tab("w", &block);
    let files = InitFiles::new(&ctx, "w");
    fs::write(files.log(), "step 1\r\nfailed\n").unwrap();
    fs::write(scratch.dir.path().join("inits/w/exit"), "3\n").unwrap();
    let mut lines = Lines::default();
    assert_eq!(Init::wait(&ctx, "w", &mut lines).unwrap(), 3);
    assert_eq!(&lines.out[1..], ["step 1", "failed"]);
    assert!(Init::restart(&ctx, "nope", &mut Lines::default()).is_err());
}

mod master {
    use rexomp_domain::state::Master;
    use rexomp_store::apply::Applier;

    use super::super::fakes::{CLOCK, MASTER, Scratch};
    use super::super::master::MasterCommand;
    use super::Kit;

    const DEAD: u32 = 0x7fff_fff0;

    fn master(id: &str, pid: u32, active: u64, file: Option<&str>) -> Master {
        Master {
            id: id.to_owned(),
            block: id.to_owned(),
            rex_session: "session:s".to_owned(),
            window: format!("window:{id}"),
            pid: Some(pid),
            omp_session_file: file.map(str::to_owned),
            started_at: 1,
            last_active_at: active,
            dashboard_block: None,
        }
    }

    #[test]
    fn resumes_the_latest_master_session_no_live_process_holds() {
        let s = Scratch::new();
        let file = |name: &str| {
            let path = s.base.join(name);
            std::fs::write(&path, "{}").unwrap();
            path.display().to_string()
        };
        let (old, held, gone) = (
            file("old.jsonl"),
            file("held.jsonl"),
            s.base.join("gone.jsonl").display().to_string(),
        );
        let me = std::process::id();
        let state = rexomp_domain::state::State {
            masters: vec![
                master("m1", DEAD, 10, Some(&old)),
                master("m2", me, 50, Some(&held)),
                master("m3", DEAD, 90, Some(&gone)),
            ],
            ..Default::default()
        };
        assert_eq!(
            MasterCommand::resume_file(&state, "block:new").as_deref(),
            Some(old.as_str())
        );
        // The pane that held a session resumes it even though its pid is alive (it is us).
        assert_eq!(
            MasterCommand::resume_file(&state, "m2").as_deref(),
            Some(held.as_str())
        );
    }

    #[test]
    fn registering_queues_the_master_with_its_rex_place() {
        let s = Scratch::new();
        let ctx = s.master();
        let registered =
            MasterCommand::register(&ctx, MASTER, Some("/t.jsonl".to_owned())).unwrap();
        assert_eq!(registered.pid, Some(std::process::id()));
        let mut applier = Applier::open(&s.dir, &CLOCK, &Kit).unwrap();
        applier.drain().unwrap();
        let state = applier.state();
        assert_eq!(state.masters.len(), 1);
        assert_eq!(
            state.masters[0].omp_session_file.as_deref(),
            Some("/t.jsonl")
        );
        assert!(!state.masters[0].rex_session.is_empty());
    }
}

#[test]
fn spawn_reuses_a_local_or_remote_only_branch_and_wrap_keeps_only_the_preexisting_one() {
    use rexomp_domain::ports::WorktreeStart;

    let scratch = Scratch::new();
    scratch.git.with(|git| {
        git.branches.insert("mine".to_owned());
        git.remote_branches.insert("colleague".to_owned());
    });
    let brief = scratch.brief("# B\n\nx\n");
    let base = scratch.base.clone();
    let placement = move |slug: &str, _: &str| base.join(format!("demo-{slug}"));
    for (slug, branch) in [("a", "mine"), ("b", "colleague"), ("c", "fresh")] {
        let mut lines = Lines::default();
        SpawnCommand::run(
            &scratch.master(),
            &SpawnArgs {
                branch: Some(branch),
                ..spawn_args(slug, &brief, &placement)
            },
            &mut lines,
        )
        .unwrap();
    }
    let starts = scratch.git.with(|git| git.starts.clone());
    assert_eq!(
        starts,
        [
            ("mine".to_owned(), WorktreeStart::Existing),
            ("colleague".to_owned(), WorktreeStart::Tracking),
            (
                "fresh".to_owned(),
                WorktreeStart::New {
                    base: "origin/main".to_owned()
                }
            ),
        ]
    );
    let preexisting: Vec<bool> = state(&scratch)
        .rexomp_tabs
        .iter()
        .map(|w| w.branch_preexisting)
        .collect();
    assert_eq!(preexisting, [true, false, false]);

    for slug in ["a", "b"] {
        put_summary(&scratch.master(), slug, SUMMARY);
        assert_eq!(
            wrap(&scratch, slug, WrapResult::Success).unwrap(),
            WrapOutcome::Wrapped
        );
    }
    assert!(scratch.git.branch_exists(&scratch.root, "mine").unwrap());
    assert!(
        !scratch
            .git
            .branch_exists(&scratch.root, "colleague")
            .unwrap()
    );
}

mod children {
    use rexomp_domain::inbox::{InboxMessage, MessageKind};
    use rexomp_domain::ports::WorktreeStart;
    use rexomp_domain::wrap::Wrap;
    use rexomp_store::inbox::InboxTarget;

    use super::super::fakes::MASTER;
    use super::super::message::MessageCommand;
    use super::*;

    fn spawn_child(
        scratch: &Scratch,
        parent: &str,
        slug: &str,
        base: Option<&str>,
        yes: bool,
    ) -> Result<(), Failure> {
        let brief = scratch.brief("# Brief\n\nOne PR.\n");
        let root = scratch.base.clone();
        let placement = move |slug: &str, _: &str| root.join(format!("demo-{slug}"));
        let block = state(scratch)
            .rexomp_tabs
            .iter()
            .find(|tab| tab.slug == parent)
            .and_then(|tab| tab.block.clone())
            .unwrap_or_else(|| MASTER.to_owned());
        let args = SpawnArgs {
            base,
            parent: true,
            yes,
            ..spawn_args(slug, &brief, &placement)
        };
        SpawnCommand::run(
            &scratch.rexomp_tab(parent, &block),
            &args,
            &mut Lines::default(),
        )
    }

    fn inbox(scratch: &Scratch, target: InboxTarget) -> Vec<InboxMessage> {
        let new = target.root(&scratch.dir).unwrap().join("new");
        fs::read_dir(new).map_or_else(
            |_| Vec::new(),
            |entries| {
                entries
                    .map(|entry| {
                        serde_json::from_slice(&fs::read(entry.unwrap().path()).unwrap()).unwrap()
                    })
                    .collect()
            },
        )
    }

    fn tab(scratch: &Scratch, slug: &str) -> rexomp_domain::state::RexompTab {
        state(scratch)
            .rexomp_tabs
            .into_iter()
            .find(|tab| tab.slug == slug)
            .unwrap()
    }

    #[test]
    fn a_child_spawn_is_refused_without_yes_from_a_child_past_six_or_for_an_unknown_parent() {
        let scratch = Scratch::new();
        spawn(&scratch, "p").unwrap();
        let tabs = || state(&scratch).rexomp_tabs.len();

        let no_yes = spawn_child(&scratch, "p", "c0", None, false).unwrap_err();
        assert!(no_yes.message.contains("--yes"), "{}", no_yes.message);
        let ghost = spawn_child(&scratch, "ghost", "c0", None, true).unwrap_err();
        assert!(
            ghost.message.contains("ghost does not exist"),
            "{}",
            ghost.message
        );
        let brief = scratch.brief("# Brief\n");
        let root = scratch.base.clone();
        let placement = move |slug: &str, _: &str| root.join(format!("demo-{slug}"));
        let from_master = SpawnArgs {
            parent: true,
            yes: true,
            ..spawn_args("c0", &brief, &placement)
        };
        assert!(SpawnCommand::run(&scratch.master(), &from_master, &mut Lines::default()).is_err());
        let plain = SpawnCommand::run(
            &scratch.rexomp_tab("p", &block_of(&scratch, "p")),
            &spawn_args("c0", &brief, &placement),
            &mut Lines::default(),
        )
        .unwrap_err();
        assert!(plain.message.contains("--parent"), "{}", plain.message);
        let missing_base = spawn_child(&scratch, "p", "c0", Some("nope"), true).unwrap_err();
        assert!(
            missing_base
                .message
                .contains("neither locally nor on origin")
        );
        assert_eq!(tabs(), 1);
        assert_eq!(pings(&scratch), 0);

        spawn_child(&scratch, "p", "c0", Some("p"), true).unwrap();
        let child = tab(&scratch, "c0");
        assert_eq!(child.parent.as_deref(), Some("p"));
        assert_eq!(child.base, "p");
        assert_eq!(
            scratch.git.with(|git| git.starts.last().cloned()),
            Some((
                "c0".to_owned(),
                WorktreeStart::New {
                    base: "p".to_owned()
                }
            ))
        );
        let memory = state(&scratch).memory;
        assert!(memory.contains_key("briefs/p/c0.md"));
        assert!(!memory.contains_key("briefs/c0.md"));
        assert_eq!(
            scratch.rex.opened.lock().unwrap().last().unwrap().label,
            "↳ [Chore] C0"
        );
        assert_eq!(
            scratch.rex.moved.lock().unwrap().as_slice(),
            [(child.window.unwrap(), tab(&scratch, "p").window.unwrap())]
        );

        let grandchild = spawn_child(&scratch, "c0", "g", None, true).unwrap_err();
        assert!(
            grandchild
                .message
                .contains("only a tab spawned by the master can have children"),
            "{}",
            grandchild.message
        );
        for n in 1..6 {
            spawn_child(&scratch, "p", &format!("c{n}"), None, true).unwrap();
        }
        // Each sibling goes after the previous one, so Rex shows them in spawn order.
        let window = |slug: &str| tab(&scratch, slug).window.unwrap();
        let moved = scratch.rex.moved.lock().unwrap().clone();
        let expected: Vec<(String, String)> = (1..6)
            .map(|n| (window(&format!("c{n}")), window(&format!("c{}", n - 1))))
            .collect();
        assert_eq!(moved[1..], expected[..]);
        let seventh = spawn_child(&scratch, "p", "c6", None, true).unwrap_err();
        assert!(
            seventh.message.contains("6 active children"),
            "{}",
            seventh.message
        );
        assert_eq!(tabs(), 7);
    }

    #[test]
    fn report_reaches_the_parent_and_tell_the_child_only_between_them() {
        let scratch = Scratch::new();
        spawn(&scratch, "p").unwrap();
        spawn(&scratch, "q").unwrap();
        spawn_child(&scratch, "p", "c", None, true).unwrap();
        let pane = |slug: &str| scratch.rexomp_tab(slug, &block_of(&scratch, slug));
        let lines = &mut Lines::default();

        MessageCommand::report(&pane("c"), "PR #4 opened", lines).unwrap();
        let reports = inbox(&scratch, InboxTarget::Tab("p".to_owned()));
        assert_eq!(reports.len(), 1);
        assert_eq!(
            (
                reports[0].kind,
                reports[0].from.as_str(),
                reports[0].text.as_str()
            ),
            (MessageKind::Report, "c", "PR #4 opened")
        );
        MessageCommand::tell(&pane("p"), "c", "rebase on main", lines).unwrap();
        let tells = inbox(&scratch, InboxTarget::Tab("c".to_owned()));
        assert_eq!(tells.len(), 1);
        assert_eq!(
            (tells[0].kind, tells[0].from.as_str()),
            (MessageKind::Tell, "parent:p")
        );

        assert!(MessageCommand::report(&pane("p"), "hi", lines).is_err());
        assert!(MessageCommand::report(&scratch.shell(), "hi", lines).is_err());
        assert!(MessageCommand::report(&pane("c"), "  ", lines).is_err());
        let stranger = MessageCommand::tell(&pane("q"), "c", "hi", lines).unwrap_err();
        assert!(
            stranger.message.contains("only its parent"),
            "{}",
            stranger.message
        );
        assert!(MessageCommand::tell(&pane("c"), "p", "hi", lines).is_err());
        assert!(MessageCommand::tell(&pane("p"), "ghost", "hi", lines).is_err());
        assert_eq!(inbox(&scratch, InboxTarget::Tab("p".to_owned())).len(), 1);
        assert_eq!(inbox(&scratch, InboxTarget::Tab("c".to_owned())).len(), 1);
        assert_eq!(pings(&scratch), 0);
    }

    #[test]
    fn ask_and_trigger_agents_report_to_the_master_and_other_roles_without_a_parent_are_refused() {
        let scratch = Scratch::new();
        spawn(&scratch, "p").unwrap();
        let lines = &mut Lines::default();

        MessageCommand::report(&scratch.agent("ask", Some("01X")), "spawn it", lines).unwrap();
        MessageCommand::report(&scratch.agent("ask", None), "older ask", lines).unwrap();
        let mut trigger = scratch.agent("trigger", None);
        trigger.env.trigger = Some("reviews".to_owned());
        MessageCommand::report(&trigger, "fixed", lines).unwrap();
        MessageCommand::report(&scratch.agent("trigger", None), "no id", lines).unwrap();
        let mut reports = inbox(&scratch, InboxTarget::Masters);
        reports.sort_by(|a, b| a.text.cmp(&b.text));
        let got: Vec<_> = reports
            .iter()
            .map(|m| (m.kind, m.from.as_str(), m.text.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                (MessageKind::Report, "trigger:reviews", "fixed"),
                (MessageKind::Report, "trigger", "no id"),
                (MessageKind::Report, "ask", "older ask"),
                (MessageKind::Report, "ask:01X", "spawn it")
            ]
        );
        assert_eq!(lines.out, ["reported to the master"; 4]);

        let orphan = scratch.rexomp_tab("p", &block_of(&scratch, "p"));
        let refused = MessageCommand::report(&orphan, "hi", lines).unwrap_err();
        assert!(
            refused.message.contains("child rexompTab"),
            "{}",
            refused.message
        );
        for role in ["master", "setup", "dashboard"] {
            let refused =
                MessageCommand::report(&scratch.agent(role, None), "hi", lines).unwrap_err();
            assert!(
                refused.message.contains("an ask agent"),
                "{}",
                refused.message
            );
        }
        assert_eq!(pings(&scratch), 4);
        assert!(inbox(&scratch, InboxTarget::Tab("p".to_owned())).is_empty());
    }

    #[test]
    fn a_childs_wrap_from_anywhere_pings_its_parent_and_cites_its_nested_summary() {
        let scratch = Scratch::new();
        spawn(&scratch, "p").unwrap();
        spawn_child(&scratch, "p", "c", None, true).unwrap();
        put_summary(&scratch.master(), "p/c", SUMMARY);
        let args = WrapArgs {
            result: Some(WrapResult::Success),
            slug: Some("c"),
        };
        assert_eq!(
            WrapCommand::run(&scratch.shell(), &args, &mut Lines::default()).unwrap(),
            WrapOutcome::Wrapped
        );

        assert_eq!(pings(&scratch), 0);
        let pinged = inbox(&scratch, InboxTarget::Tab("p".to_owned()));
        assert_eq!(pinged.len(), 1);
        assert_eq!(pinged[0].kind, MessageKind::Wrap);
        assert_eq!(pinged[0].reference.as_deref(), Some("summaries/p/c.md"));
        let state = state(&scratch);
        let line = state.done.values().next().unwrap().get("c").unwrap();
        assert!(line.ends_with("— summaries/p/c.md"), "{line}");
        assert!(state.memory.contains_key("summaries/archive/c.brief.md"));
        assert!(!state.memory.contains_key("briefs/p/c.md"));
    }

    #[test]
    fn a_parents_wrap_checks_its_whole_batch_first_then_wraps_children_then_itself() {
        let scratch = Scratch::new();
        spawn(&scratch, "p").unwrap();
        for child in ["a", "b", "old"] {
            spawn_child(&scratch, "p", child, None, true).unwrap();
        }
        put_summary(
            &scratch.master(),
            "p/old",
            "Result: cancelled\n\nDropped.\n\nomp session: o\n",
        );
        wrap(&scratch, "old", WrapResult::Cancelled).unwrap();
        put_summary(&scratch.master(), "p/a", SUMMARY);
        put_summary(
            &scratch.master(),
            "p",
            "Result: success\n\nShipped through a.\n\nomp session: x\n",
        );
        let worktree = scratch.worktree("b");
        scratch.git.with(|git| git.dirty.insert(worktree.clone()));
        let pending = Intents::list(&scratch.dir).unwrap().len();

        let refused = wrap(&scratch, "p", WrapResult::Success).unwrap_err();
        assert_eq!(refused.code, 2);
        for problem in ["b: ", "uncommitted", "p: ", "b, old"] {
            assert!(
                refused.message.contains(problem),
                "{problem}: {}",
                refused.message
            );
        }
        assert_eq!(Intents::list(&scratch.dir).unwrap().len(), pending);
        for slug in ["p", "a", "b"] {
            assert_eq!(
                tab(&scratch, slug).status,
                RexompTabStatus::Active,
                "{slug}"
            );
        }
        assert_eq!(inbox(&scratch, InboxTarget::Tab("p".to_owned())).len(), 1);
        assert_eq!(pings(&scratch), 0);

        scratch.git.with(|git| git.dirty.remove(&worktree));
        put_summary(
            &scratch.master(),
            "p",
            "Result: success\n\nShipped through a; b left for later; old dropped.\n\nomp session: x\n",
        );
        assert_eq!(
            wrap(&scratch, "p", WrapResult::Success).unwrap(),
            WrapOutcome::Wrapped
        );
        let results: Vec<Option<String>> = ["a", "b", "p"]
            .iter()
            .map(|slug| tab(&scratch, slug).result)
            .collect();
        assert_eq!(
            results,
            [Some("success"), Some("cancelled"), Some("success")].map(|r| r.map(str::to_owned))
        );
        assert_eq!(
            state(&scratch).memory["summaries/p/b.md"],
            Wrap::cascade_summary("p")
        );
        assert_eq!(inbox(&scratch, InboxTarget::Tab("p".to_owned())).len(), 3);
        assert_eq!(pings(&scratch), 1);
    }
}
