use super::*;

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
            agent: Some("claude"),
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
    assert_eq!(rexomp_tab.agent.as_deref(), Some("claude"));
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
fn a_spawn_takes_the_ready_worktree() {
    let scratch = Scratch::new();
    let ready = scratch.base.join("demo-_ready");
    scratch
        .git
        .worktree_add_detached(&scratch.root, &ready, "origin/main")
        .unwrap();
    let meta = scratch.dir.path().join("ready").join("meta.json");
    fs::create_dir_all(meta.parent().unwrap()).unwrap();
    fs::write(
        &meta,
        serde_json::json!({
            "status": "ready",
            "path": ready,
            "base": "origin/main",
            "commit": "bbbbbbbb",
        })
        .to_string(),
    )
    .unwrap();
    let brief = scratch.brief("# Brief\n\nAdd a CSV export.\n");
    let base = scratch.base.clone();
    let placement = move |slug: &str, _: &str| base.join(format!("demo-{slug}"));
    let mut lines = Lines::default();
    SpawnCommand::run(
        &scratch.master(),
        &SpawnArgs {
            ready_worktree: true,
            ..spawn_args("add-export", &brief, &placement)
        },
        &mut lines,
    )
    .unwrap();

    let worktree = scratch.worktree("add-export");
    assert!(
        lines
            .out
            .contains(&"rexomp: took the ready worktree".to_owned())
    );
    assert!(worktree.is_dir() && !ready.exists());
    assert_eq!(
        scratch
            .git
            .with(|git| git.worktrees.get(&worktree).cloned()),
        Some("add-export".to_owned())
    );
    assert!(!meta.exists());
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
