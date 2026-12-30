use rexomp_agent::AgentKind;
use rexomp_domain::state::{AgentDefaults, Master};
use rexomp_store::apply::Applier;

use super::super::fakes::Lines;
use super::super::fakes::{CLOCK, MASTER, Scratch};
use super::super::master::MasterCommand;
use super::super::restart::RestartCommand;
use super::{Kit, started};
use crate::agent::{ModelFlags, StartSettings};

const DEAD: u32 = 0x7fff_fff0;

fn master(id: &str, pid: u32, active: u64, file: Option<&str>) -> Master {
    Master {
        id: id.to_owned(),
        block: id.to_owned(),
        rex_session: "session:s".to_owned(),
        window: format!("window:{id}"),
        pid: Some(pid),
        pid_started: None,
        session_file: file.map(str::to_owned),
        agent: None,
        model: None,
        effort: None,
        defaults: None,
        started_at: 1,
        last_active_at: active,
        dashboard_block: None,
    }
}

fn named(kind: AgentKind, model: &str) -> StartSettings {
    let flags = ModelFlags {
        model: Some(model),
        effort: None,
    };
    started(kind, flags)
}

#[test]
fn resumes_the_latest_master_session_no_live_process_holds() {
    let s = Scratch::new();
    let file = |name: &str| {
        let path = s.base.join(name);
        std::fs::write(&path, "{}").unwrap();
        path.display().to_string()
    };
    let (oldest, old, held, gone) = (
        file("oldest.jsonl"),
        file("old.jsonl"),
        file("held.jsonl"),
        s.base.join("gone.jsonl").display().to_string(),
    );
    let me = std::process::id();
    let state = rexomp_domain::state::State {
        masters: vec![
            master("m0", DEAD, 5, Some(&oldest)),
            master("m1", DEAD, 10, Some(&old)),
            master("m2", me, 50, Some(&held)),
            master("m3", DEAD, 90, Some(&gone)),
        ],
        ..Default::default()
    };
    let resumed = |block| {
        MasterCommand::resume_from(&state, block).and_then(|master| master.session_file.clone())
    };
    assert_eq!(resumed("block:new"), Some(old.clone()));
    // A pane goes back to its own, unless its agent still runs, suspended for example.
    assert_eq!(resumed("m0"), Some(oldest));
    assert_eq!(resumed("m2"), Some(old));
}

#[test]
fn a_session_resumed_in_another_pane_is_held_for_every_pane_that_had_it() {
    let s = Scratch::new();
    let file = s.base.join("t.jsonl");
    std::fs::write(&file, "{}").unwrap();
    let file = file.display().to_string();
    let state = |holder: u32| rexomp_domain::state::State {
        masters: vec![
            master("old", DEAD, 1, Some(&file)),
            master("new", holder, 2, Some(&file)),
        ],
        ..Default::default()
    };
    let resumed = |state, block| MasterCommand::resume_from(state, block).is_some();
    let (held, free) = (state(std::process::id()), state(DEAD));
    assert!(
        ["old", "third", "new"]
            .iter()
            .all(|block| !resumed(&held, block))
    );
    assert!(resumed(&free, "old") && resumed(&free, "third"));
    // What a pane that Rex restores waits for.
    let pids = |state, block| -> Vec<u32> {
        let agents = MasterCommand::agents_of(state, block);
        agents.iter().map(|agent| agent.pid).collect()
    };
    assert_eq!(pids(&held, "old"), [DEAD, std::process::id()]);
    assert!(pids(&held, "third").is_empty());
}

#[test]
fn a_pid_that_another_process_got_since_holds_nothing() {
    let s = Scratch::new();
    let file = s.base.join("t.jsonl");
    std::fs::write(&file, "{}").unwrap();
    let state = |started| rexomp_domain::state::State {
        masters: vec![Master {
            pid_started: started,
            ..master("m", std::process::id(), 1, file.to_str())
        }],
        ..Default::default()
    };
    let started = rexomp_exec::Process::started(std::process::id());
    assert!(MasterCommand::resume_from(&state(started), "other").is_none());
    assert!(MasterCommand::resume_from(&state(Some(1)), "other").is_some());
}

#[test]
fn registering_queues_the_master_with_its_rex_place() {
    let s = Scratch::new();
    let ctx = s.master();
    let registered = MasterCommand::register(
        &ctx,
        MASTER,
        Some("/t.jsonl".to_owned()),
        &named(AgentKind::Claude, "opus"),
        None,
    )
    .unwrap();
    assert_eq!(registered.pid, Some(std::process::id()));
    MasterCommand::record_agent(&ctx, &registered, DEAD).unwrap();
    let mut applier = Applier::open(&s.dir, &CLOCK, &Kit).unwrap();
    applier.drain().unwrap();
    let state = applier.state();
    assert_eq!(state.masters.len(), 1);
    assert_eq!(state.masters[0].pid, Some(DEAD));
    assert_eq!(state.masters[0].session_file.as_deref(), Some("/t.jsonl"));
    assert!(!state.masters[0].rex_session.is_empty());
    assert_eq!(state.masters[0].agent.as_deref(), Some("claude"));
    assert_eq!(state.masters[0].model.as_deref(), Some("opus"));
}

#[test]
fn a_restart_waits_for_the_subs_of_the_agents_it_closes() {
    let s = Scratch::new();
    let ctx = s.master();
    let omp = started(AgentKind::Omp, ModelFlags::default());
    MasterCommand::register(&ctx, MASTER, None, &omp, None).unwrap();
    s.start_sub("s1", "block:an ask it leaves open", None);
    let busy = || RestartCommand::count_busy(&ctx, &RestartCommand::get_targets(&ctx).unwrap());
    assert_eq!(busy(), 0);
    s.start_sub("s2", MASTER, None);
    assert_eq!(busy(), 1);
}

#[test]
fn a_restart_resumes_a_master_with_a_session_and_starts_one_without_anew_as_it_was() {
    let reopened = |has_session: bool, defaults: Option<AgentDefaults>| {
        let s = Scratch::new();
        let ctx = s.master();
        let file = s.base.join("t.jsonl");
        if has_session {
            std::fs::write(&file, "{}").unwrap();
        }
        MasterCommand::register(
            &ctx,
            MASTER,
            Some(file.display().to_string()),
            &named(AgentKind::Agy, "m"),
            defaults,
        )
        .unwrap();
        let targets = RestartCommand::get_targets(&ctx).unwrap();
        let closed = RestartCommand::close(&ctx, targets);
        RestartCommand::reopen(&ctx, &closed, &mut Lines::default());
        let opened = s.rex.opened.lock().unwrap();
        let argv = opened.last().unwrap().argv.join(" ");
        argv.rsplit_once("/usr/bin/true ").unwrap().1.to_owned()
    };
    assert_eq!(reopened(true, None), "resume");
    assert_eq!(reopened(false, None), "master --agent agy --model m");
    let high = AgentDefaults {
        model: None,
        effort: Some("high".to_owned()),
    };
    assert_eq!(
        reopened(false, Some(high)),
        r#"master --agent agy --model m --defaults {"effort":"high"}"#
    );
}
