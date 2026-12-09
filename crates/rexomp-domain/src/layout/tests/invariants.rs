use proptest::prelude::*;

use super::*;

#[derive(Clone, Debug)]
enum Step {
    Open(PaneKind, Option<u8>),
    Band(u8),
    Done(usize),
    Close(usize),
    Tick(u64),
}

fn step() -> impl Strategy<Value = Step> {
    let kind = prop_oneof![
        Just(PaneKind::Agent),
        Just(PaneKind::Agent),
        Just(PaneKind::Ask),
        Just(PaneKind::Onboarding),
        Just(PaneKind::Service),
        Just(PaneKind::Init),
    ];
    prop_oneof![
        4 => (kind, proptest::option::of(0u8..4)).prop_map(|(k, key)| Step::Open(k, key)),
        1 => (0u8..3).prop_map(Step::Band),
        2 => (0usize..8).prop_map(Step::Done),
        1 => (0usize..8).prop_map(Step::Close),
        2 => (0u64..16_000).prop_map(Step::Tick),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// §13.6: the anchor leftmost and full height, the agent column right next to it and full
    /// height, the command column after it, then the right area, equal heights per column with
    /// the band stack as more panes on top of R, reuse only within 12 s (asserted in
    /// `World::open`), and no label read.
    #[test]
    fn random_open_done_close_sequences_keep_the_layout_invariants(
        steps in proptest::collection::vec(step(), 1..40)
    ) {
        let mut world = World::new();
        for step in steps {
            match step {
                Step::Open(kind, key) => {
                    let key = key.map(|k| format!("k{k}"));
                    world.open(kind, key.as_deref());
                }
                Step::Band(key) => world.stack(&format!("band{key}"), None),
                Step::Done(index) => world.done(index),
                Step::Close(index) => world.close_nth(index),
                Step::Tick(ms) => world.tick(ms),
            }
            world.check();
        }
    }
}
