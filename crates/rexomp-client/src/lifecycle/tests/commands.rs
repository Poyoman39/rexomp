use super::*;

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
    assert!(!RespawnCommand::run(&ctx, &slugs(&["a"]), ModelFlags::default(), &mut lines).unwrap());
    assert!(lines.warn[0].contains("still open"));
    // b's pane closed: reopened, resumed.
    scratch.rex.block_close(&block_of(&scratch, "b")).unwrap();
    let old = block_of(&scratch, "b");
    assert!(
        RespawnCommand::run(
            &ctx,
            &slugs(&["b"]),
            ModelFlags::default(),
            &mut Lines::default()
        )
        .unwrap()
    );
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
    assert!(
        !RespawnCommand::run(&ctx, &slugs(&["c", "d"]), ModelFlags::default(), &mut lines).unwrap()
    );
    assert!(lines.warn[0].contains("wrap --slug c"));
    assert!(lines.warn[1].contains("no rexompTab d"));
}

/// Records that the agent of `slug` runs, or ran, in `pid`.
fn record_agent(scratch: &Scratch, slug: &str, pid: u32) {
    Claim::record(&scratch.master(), slug, pid).unwrap();
}

/// Has `block` show `program`, as Rex says of its foreground.
fn show(scratch: &Scratch, block: &str, program: &str) {
    let mut foreground = scratch.rex.foreground.lock().unwrap();
    foreground.insert(block.to_owned(), program.to_owned());
}

const DEAD: u32 = 0x7fff_fff0;

#[test]
fn a_respawn_replaces_the_shell_rex_left_but_never_a_pane_whose_agent_runs() {
    let scratch = Scratch::new();
    spawn(&scratch, "a").unwrap();
    let old = block_of(&scratch, "a");
    let ctx = scratch.master();
    let beside = PaneSpec {
        anchor: old.clone(),
        kind: PaneKind::Band,
        label: "Work".to_owned(),
        key: None,
        rows: None,
        argv: vec!["true".to_owned()],
        cwd: "/".into(),
    };
    let beside = LayoutExec::open(&ctx, &beside).unwrap().block;
    let respawn = || {
        let mut lines = Lines::default();
        let slugs = ["a".to_owned()];
        let done = RespawnCommand::run(&ctx, &slugs, ModelFlags::default(), &mut lines);
        (done.unwrap(), lines.warn.concat())
    };
    record_agent(&scratch, "a", std::process::id());
    let (done, warning) = respawn();
    assert!(!done && warning.contains("still open"), "{warning}");
    // Its pane closed, but the agent has not ended.
    scratch.rex.block_close(&old).unwrap();
    let (done, warning) = respawn();
    assert!(!done && warning.contains("conversation open"), "{warning}");
    scratch.rex.blocks.lock().unwrap().insert(old.clone());

    // The agent ended, and the user runs something in the shell left there.
    record_agent(&scratch, "a", DEAD);
    show(&scratch, &old, "vim");
    let (done, warning) = respawn();
    assert!(!done && warning.contains("still open"), "{warning}");
    assert!(scratch.rex.alive(&old));

    show(&scratch, &old, "zsh");
    assert_eq!(respawn(), (true, String::new()));
    assert_ne!(block_of(&scratch, "a"), old);
    assert!(!scratch.rex.alive(&old) && !scratch.rex.alive(&beside));
    // The new pane's agent is not known yet: a second respawn does not take it for a shell.
    assert!(respawn().1.contains("still open"));
}

#[test]
fn a_respawn_from_a_pane_it_replaces_closes_that_one_last() {
    let scratch = Scratch::new();
    let slugs = ["a", "b"].map(str::to_owned);
    // Opened by a rexomp that did not record the agent: the shell is all there is to see, and in
    // the pane this is typed in, rexomp itself.
    for slug in &slugs {
        spawn(&scratch, slug).unwrap();
    }
    let old = slugs.each_ref().map(|slug| block_of(&scratch, slug));
    show(&scratch, &old[1], "zsh");
    let agent = scratch.rexomp_tab("a", &old[0]);
    let mut lines = Lines::default();
    let own = &slugs[..1];
    assert!(!RespawnCommand::run(&agent, own, ModelFlags::default(), &mut lines).unwrap());
    let mut ctx = scratch.master();
    ctx.env.rex_block = Some(old[0].clone());
    assert!(RespawnCommand::run(&ctx, &slugs, ModelFlags::default(), &mut lines).unwrap());
    assert_eq!(
        *scratch.rex.closed.lock().unwrap(),
        [old[1].as_str(), &old[0]]
    );
}

#[test]
fn a_respawn_leaves_the_master_that_started_in_the_tab_s_pane() {
    let scratch = Scratch::new();
    spawn(&scratch, "a").unwrap();
    let old = block_of(&scratch, "a");
    record_agent(&scratch, "a", DEAD);
    let ctx = scratch.master();
    let omp = started(AgentKind::Omp, ModelFlags::default());
    MasterCommand::register(&ctx, &old, None, &omp, None).unwrap();
    let slugs = ["a".to_owned()];
    let mut lines = Lines::default();
    assert!(RespawnCommand::run(&ctx, &slugs, ModelFlags::default(), &mut lines).unwrap());
    assert_ne!(block_of(&scratch, "a"), old);
    assert!(scratch.rex.alive(&old));
}

#[test]
fn a_start_that_never_finishes_refuses_the_others_instead_of_blocking_them() {
    let scratch = Scratch::new();
    let ctx = scratch.master();
    let held = Claim::take(&ctx).unwrap();
    let refused = Claim::take(&ctx).err().unwrap();
    assert!(refused.message.contains("does not finish"), "{refused}");
    drop(held);
    assert!(Claim::take(&ctx).is_ok());
}

#[test]
fn a_restored_tab_is_taken_once_and_only_by_its_own_pane() {
    let scratch = Scratch::new();
    spawn(&scratch, "a").unwrap();
    let ctx = scratch.master();
    let block = block_of(&scratch, "a");
    let place = scratch.rex.block_inspect(&block).unwrap();
    let elsewhere = scratch.rex.block_inspect(MASTER).unwrap();
    assert!(Claim::tab(&ctx, "a", Some(&elsewhere)).is_err());
    // Rex said that the pane closed when it stopped.
    let closed = Op::RexompTabRexTabClosed {
        slug: "a".to_owned(),
        block,
    };
    ctx.queue(closed).unwrap();
    Claim::tab(&ctx, "a", Some(&place)).unwrap();
    let tab = state(&scratch).rexomp_tabs.remove(0);
    assert!(!tab.tab_closed());
    assert_eq!(tab.agent_process.unwrap().pid, std::process::id());

    record_agent(&scratch, "a", std::process::id());
    let taken = Claim::tab(&ctx, "a", Some(&place)).unwrap_err();
    assert!(taken.message.contains("conversation open"), "{taken}");
}

fn spawn_with(scratch: &Scratch, slug: &str, agent: AgentKind) {
    let brief = scratch.brief("# Brief\n\nx\n");
    let placement = |slug: &str, _: &str| scratch.worktree(slug);
    let args = SpawnArgs {
        start: started(agent, ModelFlags::default()),
        ..spawn_args(slug, &brief, &placement)
    };
    SpawnCommand::run(&scratch.master(), &args, &mut Lines::default()).unwrap();
}

#[test]
fn a_respawn_keeps_the_agent_recorded_at_spawn() {
    let scratch = Scratch::new();
    spawn_with(&scratch, "w", AgentKind::Codex);
    scratch.rex.block_close(&block_of(&scratch, "w")).unwrap();
    let slugs = ["w".to_owned()];
    assert!(
        RespawnCommand::run(
            &scratch.master(),
            &slugs,
            ModelFlags::default(),
            &mut Lines::default()
        )
        .unwrap()
    );
    assert_eq!(
        state(&scratch).rexomp_tabs[0].agent.as_deref(),
        Some("codex")
    );
}

/// Rewrites the recorded agent of `slug` to `command`, as rexomp 1.59 could record it.
fn record_removed_agent(scratch: &Scratch, slug: &str) {
    let ctx = scratch.master();
    let mut applier = Applier::open(&scratch.dir, &CLOCK, &Kit).unwrap();
    applier.drain().unwrap();
    drop(applier);
    let file = scratch.dir.path().join("rexomp-tabs.json");
    let mut doc: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    doc["rexomp_tabs"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|tab| tab["slug"] == slug)
        .for_each(|tab| tab["agent"] = "command".into());
    fs::write(&file, doc.to_string()).unwrap();
    assert_eq!(
        ctx.rexomp_tab(&ctx.state().unwrap(), slug)
            .unwrap()
            .agent
            .as_deref(),
        Some("command")
    );
}

#[test]
fn a_tab_of_the_removed_agent_is_not_reopened_but_still_listed_and_wrapped() {
    let scratch = Scratch::new();
    spawn(&scratch, "old").unwrap();
    record_removed_agent(&scratch, "old");
    let block = block_of(&scratch, "old");
    scratch.rex.block_close(&block).unwrap();
    let opened = scratch.rex.opened.lock().unwrap().len();
    let mut lines = Lines::default();
    let slugs = ["old".to_owned()];
    assert!(
        !RespawnCommand::run(&scratch.master(), &slugs, ModelFlags::default(), &mut lines).unwrap()
    );
    assert_eq!(
        lines.warn,
        [
            "rexomp: respawn old: the `command` agent was removed in rexomp 1.60.0, so this tab cannot be reopened; finish it with `rexomp wrap --slug old`, or spawn a new one"
        ]
    );
    assert_eq!(scratch.rex.opened.lock().unwrap().len(), opened);

    let mut lines = Lines::default();
    LsCommand::run(&scratch.master(), &BTreeMap::new(), &mut lines).unwrap();
    assert!(lines.out[1].contains("old"), "{:?}", lines.out);

    commit_and_push(&scratch, "old");
    put_summary(&scratch.master(), "old", SUMMARY);
    let args = WrapArgs {
        result: Some(WrapResult::Success),
        slug: Some("old"),
    };
    WrapCommand::run(&scratch.shell(), &args, &mut Lines::default()).unwrap();
    assert_eq!(
        state(&scratch).rexomp_tabs[0].status,
        RexompTabStatus::Wrapped
    );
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
    let prs = BTreeMap::from([("a".to_owned(), FakeGh::pr(PrState::Open).unwrap())]);
    let mut lines = Lines::default();
    LsCommand::run(&scratch.master(), &prs, &mut lines).unwrap();
    assert!(lines.out[0].starts_with("SLUG  NAME"));
    assert!(
        lines.out[1].contains("alive") && lines.out[1].contains("#9 OPEN"),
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

#[test]
fn a_restarted_tab_keeps_its_settings_and_a_wrap_removes_its_prompt() {
    let scratch = Scratch::new();
    let brief = scratch.brief("# Brief\n\nx\n");
    let placement = |slug: &str, _: &str| scratch.worktree(slug);
    let flags = ModelFlags {
        model: None,
        effort: Some("high"),
    };
    let args = SpawnArgs {
        start: started(AgentKind::Claude, flags),
        ..spawn_args("w", &brief, &placement)
    };
    let ctx = scratch.master();
    SpawnCommand::run(&ctx, &args, &mut Lines::default()).unwrap();
    let (block, defaults) = (
        block_of(&scratch, "w"),
        state(&scratch).rexomp_tabs[0].defaults.clone(),
    );
    assert!(defaults.is_some());

    let targets = RestartCommand::get_targets(&ctx).unwrap();
    let closed = RestartCommand::close(&ctx, targets);
    RestartCommand::reopen(&ctx, &closed, &mut Lines::default());
    assert_ne!(block_of(&scratch, "w"), block);
    let argv = scratch
        .rex
        .opened
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .argv
        .join(" ");
    assert!(
        argv.ends_with("_run rexomp_tab w --effort high --respawn"),
        "{argv}"
    );
    let tab = state(&scratch).rexomp_tabs[0].clone();
    assert_eq!(
        (tab.effort.as_deref(), tab.defaults),
        (Some("high"), defaults)
    );

    let prompt = TabFiles::prompt(&scratch.dir, "w");
    fs::create_dir_all(prompt.parent().unwrap()).unwrap();
    fs::write(&prompt, "prompt").unwrap();
    commit_and_push(&scratch, "w");
    put_summary(&ctx, "w", SUMMARY);
    wrap(&scratch, "w", WrapResult::Success).unwrap();
    assert!(!prompt.exists());
}
