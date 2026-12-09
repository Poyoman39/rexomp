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
