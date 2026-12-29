use rexomp_domain::ops::Op;
use rexomp_domain::state::SubStatus;

use super::*;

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
    scratch
        .gh
        .set(super::super::fakes::FakeGh::pr(PrState::Open));
    let open = refused(WrapResult::Success);
    assert_eq!(open.code, 2);
    assert!(open.message.contains("PR #9 is still open"));
    scratch
        .gh
        .set(super::super::fakes::FakeGh::pr(PrState::Closed));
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
    scratch.gh.set(super::super::fakes::FakeGh::timeout());
    assert!(
        refused(WrapResult::Success)
            .message
            .contains("could not confirm the PR is merged")
    );
    unchanged(&scratch);

    // A squash-merged PR leaves the branch's commits unpushed: gh's MERGED lets the wrap go on.
    scratch
        .gh
        .set(super::super::fakes::FakeGh::pr(PrState::Merged));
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
fn a_wrap_waits_for_the_tab_s_running_subs() {
    let scratch = Scratch::new();
    spawn(&scratch, "w").unwrap();
    put_summary(&scratch.shell(), "w", SUMMARY);
    commit_and_push(&scratch, "w");
    // Started from the block the tab had before a respawn.
    scratch.start_sub("s1", "block:before", Some("w"));
    let refused = wrap(&scratch, "w", WrapResult::Success).unwrap_err();
    assert_eq!(refused.code, 2);
    assert!(refused.message.contains("coder (s1)"), "{refused}");
    scratch
        .shell()
        .queue(Op::SubStatusSet {
            id: "s1".to_owned(),
            status: SubStatus::Stopped,
            answer: None,
        })
        .unwrap();
    assert_eq!(
        wrap(&scratch, "w", WrapResult::Success).unwrap(),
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
    scratch.gh.set(super::super::fakes::FakeGh::timeout());
    wrap(scratch, "w", WrapResult::Success).unwrap()
}

fn assert_wrapped(scratch: &Scratch) {
    let state = state(scratch);
    let rexomp_tab = &state.rexomp_tabs[0];
    assert_eq!(rexomp_tab.status, RexompTabStatus::Wrapped);
    assert_eq!(rexomp_tab.result, Some(WrapResult::Success));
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
    scratch.gh.set(super::super::fakes::FakeGh::timeout());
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
    scratch.gh.set(super::super::fakes::FakeGh::timeout());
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

/// A rexompTab spawned with `spawn.worktree = false`; a child of `parent` when given.
fn spawn_in_place(scratch: &Scratch, slug: &str, parent: Option<&str>) {
    let brief = scratch.brief("# Brief\n\nFix the typo.\n");
    let base = scratch.base.clone();
    let placement = move |slug: &str, _: &str| base.join(format!("demo-{slug}"));
    let args = SpawnArgs {
        worktree: false,
        parent: parent.is_some(),
        yes: parent.is_some(),
        ..spawn_args(slug, &brief, &placement)
    };
    let ctx = match parent {
        Some(parent) => scratch.rexomp_tab(parent, &block_of(scratch, parent)),
        None => scratch.master(),
    };
    SpawnCommand::run(&ctx, &args, &mut Lines::default()).unwrap();
}

/// Every git or gh answer would refuse the wrap: the main checkout dirty, `main` unpushed, an
/// open PR for it.
fn trap_git_and_gh(scratch: &Scratch) {
    scratch.git.with(|git| {
        git.root_dirty = true;
        git.unpushed
            .insert("main".to_owned(), vec!["abc the user's".to_owned()]);
    });
    scratch
        .gh
        .set(super::super::fakes::FakeGh::pr(PrState::Open));
}

fn assert_wrapped_in_place(scratch: &Scratch, slug: &str) {
    let state = state(scratch);
    let tab = state.rexomp_tabs.iter().find(|w| w.slug == slug).unwrap();
    assert!(tab.in_place);
    assert_eq!(tab.status, RexompTabStatus::Wrapped);
    assert_eq!(
        tab.wrap.as_ref().unwrap().steps_done.len(),
        WrapStep::ALL.len()
    );
    assert!(scratch.root.is_dir());
    assert!(scratch.git.branch_exists(&scratch.root, "main").unwrap());
    let line = state
        .done
        .values()
        .find_map(|lines| lines.get(slug))
        .unwrap();
    assert!(!line.contains("PR"), "{line}");
    assert!(
        state
            .memory
            .contains_key(&format!("summaries/archive/{slug}.brief.md"))
    );
    assert!(!scratch.rex.alive(tab.block.as_ref().unwrap()));
}

#[test]
fn an_in_place_tab_wraps_without_touching_git_or_gh() {
    let scratch = Scratch::new();
    spawn_in_place(&scratch, "w", None);
    put_summary(&scratch.master(), "w", SUMMARY);
    trap_git_and_gh(&scratch);
    assert_eq!(
        wrap(&scratch, "w", WrapResult::Success).unwrap(),
        WrapOutcome::Wrapped
    );
    assert_wrapped_in_place(&scratch, "w");
    assert_eq!(pings(&scratch), 1);
}

#[test]
fn an_interrupted_in_place_wrap_resumes_and_finishes() {
    for stop in WrapStep::ALL {
        let scratch = Scratch::new();
        spawn_in_place(&scratch, "w", None);
        put_summary(&scratch.master(), "w", SUMMARY);
        trap_git_and_gh(&scratch);
        let args = WrapArgs {
            result: Some(WrapResult::Success),
            slug: None,
        };
        let outcome = WrapCommand::run_until(
            &scratch.rexomp_tab("w", &block_of(&scratch, "w")),
            &args,
            &mut Lines::default(),
            &mut |step| step != stop,
        );
        assert_eq!(outcome.unwrap(), WrapOutcome::Interrupted(stop));

        let resume = WrapArgs {
            result: None,
            slug: Some("w"),
        };
        assert_eq!(
            WrapCommand::run(&scratch.shell(), &resume, &mut Lines::default()).unwrap(),
            WrapOutcome::Wrapped,
            "stopped at {stop:?}"
        );
        assert_wrapped_in_place(&scratch, "w");
        assert_eq!(pings(&scratch), 1);
    }
}

#[test]
fn a_worktree_parent_wraps_with_its_in_place_child() {
    let scratch = Scratch::new();
    spawn(&scratch, "p").unwrap();
    spawn_in_place(&scratch, "c", Some("p"));
    commit_and_push(&scratch, "p");
    put_summary(&scratch.master(), "p/c", SUMMARY);
    put_summary(
        &scratch.master(),
        "p",
        "Result: success\n\nShipped, with c's fix.\n\nomp session: x\n",
    );
    scratch.git.with(|git| {
        git.root_dirty = true;
        git.unpushed
            .insert("main".to_owned(), vec!["abc the user's".to_owned()]);
    });

    assert_eq!(
        wrap(&scratch, "p", WrapResult::Success).unwrap(),
        WrapOutcome::Wrapped
    );
    assert_wrapped_in_place(&scratch, "c");
    let state = state(&scratch);
    let parent = state.rexomp_tabs.iter().find(|w| w.slug == "p").unwrap();
    assert_eq!(parent.status, RexompTabStatus::Wrapped);
    assert!(!scratch.worktree("p").exists());
    assert!(!scratch.git.branch_exists(&scratch.root, "p").unwrap());
    assert_eq!(pings(&scratch), 1);
}
