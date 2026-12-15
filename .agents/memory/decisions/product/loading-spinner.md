# Loading spinner

Status: stale (rexomp 0.x only, compatibility removed 2026-12-15).

Status in rexomp 1.0: removed with the 0.x code; a band's first frame comes from its cached sources instead (R-U13).

Decided: a panel whose data is loading shows a mini Pistache instead of its content. Two animations exist in `src/loading.rs`: dream bubble, where Pistache sleeps under a `( Loading... )` thought bubble, and wake and chomp, where Pistache sleeps, wakes, eats the text, then sleeps again. Dream bubble is the default: the preview's Issues and Worktrees panels show it until their first refresh, only when no cache exists (see [`preview-cache.md`](preview-cache.md)). The hidden `rexomp loading-demo` command shows both.
