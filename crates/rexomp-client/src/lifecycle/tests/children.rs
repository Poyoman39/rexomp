use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::ports::WorktreeStart;
use rexomp_domain::wrap::Wrap;
use rexomp_store::inbox::InboxTarget;

use super::super::fakes::MASTER;
use super::super::message::MessageCommand;
use super::*;
use rexomp_domain::naming::ROLE_MASTER;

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
    let outsider = MessageCommand::tell(&scratch.shell(), "c", "hi", lines).unwrap_err();
    assert!(
        outsider.message.contains("the master"),
        "{}",
        outsider.message
    );
    assert!(MessageCommand::tell(&pane("c"), "p", "hi", lines).is_err());
    assert!(MessageCommand::tell(&pane("p"), "ghost", "hi", lines).is_err());
    assert_eq!(inbox(&scratch, InboxTarget::Tab("p".to_owned())).len(), 1);
    assert_eq!(inbox(&scratch, InboxTarget::Tab("c".to_owned())).len(), 1);
    assert_eq!(pings(&scratch), 0);
}

#[test]
fn the_master_tells_any_active_rexomp_tab_but_not_a_wrapped_one() {
    let scratch = Scratch::new();
    spawn(&scratch, "p").unwrap();
    spawn(&scratch, "old").unwrap();
    let master = scratch.agent(ROLE_MASTER, None);
    let lines = &mut Lines::default();

    MessageCommand::tell(&master, "p", "merge it", lines).unwrap();
    let tells = inbox(&scratch, InboxTarget::Tab("p".to_owned()));
    assert_eq!(
        tells
            .iter()
            .map(|message| (message.kind, message.from.as_str(), message.text.as_str()))
            .collect::<Vec<_>>(),
        [(MessageKind::Tell, "master", "merge it")]
    );

    put_summary(&scratch.master(), "old", SUMMARY);
    wrap(&scratch, "old", WrapResult::Success).unwrap();
    let wrapped = MessageCommand::tell(&master, "old", "hi", lines).unwrap_err();
    assert!(
        wrapped.message.contains("already wrapped"),
        "{}",
        wrapped.message
    );
    assert!(MessageCommand::tell(&master, "ghost", "hi", lines).is_err());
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
        let refused = MessageCommand::report(&scratch.agent(role, None), "hi", lines).unwrap_err();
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
    let results: Vec<Option<WrapResult>> = ["a", "b", "p"]
        .iter()
        .map(|slug| tab(&scratch, slug).result)
        .collect();
    assert_eq!(
        results,
        [
            Some(WrapResult::Success),
            Some(WrapResult::Cancelled),
            Some(WrapResult::Success)
        ]
    );
    assert_eq!(
        state(&scratch).memory["summaries/p/b.md"],
        Wrap::cascade_summary("p")
    );
    assert_eq!(inbox(&scratch, InboxTarget::Tab("p".to_owned())).len(), 3);
    assert_eq!(pings(&scratch), 1);
}
