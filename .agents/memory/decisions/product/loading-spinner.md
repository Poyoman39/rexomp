# Loading spinner

Decided: a panel whose data is loading shows a mini Pistache instead of its content. Two animations exist in `src/loading.rs`: dream bubble, where Pistache sleeps under a `( Loading... )` thought bubble, and wake and chomp, where Pistache sleeps, wakes, eats the text, then sleeps again. Dream bubble is the default: the preview's Issues and Worktrees panels show it until their first refresh, only when no cache exists (see [`preview-cache.md`](preview-cache.md)). The hidden `rexomp loading-demo` command shows both.
