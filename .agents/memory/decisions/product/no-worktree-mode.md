# rexompTabs without a worktree

Decided (1.56.0): the config key `spawn.worktree` (default `true`), usually set per project (`rexomp config set spawn.worktree false --project`), turns off git worktrees, branches and PRs for new rexompTabs. With `false`, `rexomp spawn` only opens a Rex tab running the rexompTab agent in the project's main checkout, and `rexomp wrap` only writes the summary, pings and closes the tab.

- Why: some projects do not want a branch and a PR per task; the user wants the Rex tab, the agent and the spawn/wrap flow, and handles git themselves.
- The mode is recorded on each tab at spawn (`RexompTab.in_place`), with `worktree` = the root, empty `branch` and `base`, `location_policy = "none"`. Wrap, respawn, reinit, `ls`, `review`, `_pr-refresh`, PR-trigger ownership and the Work pane decide from that flag, never from the config: the setting can change between spawn and wrap, and `wrap --slug` resumes from anywhere. A plain `#[serde(default)]` bool needs no state migration.
- Spawn refuses `--branch` and `--base` (children too) and runs no init and no ready worktree. Child tabs (`--parent`) work.
- The agent never commits or pushes. It wraps only when the user asks (`/rx-wrap`, the Wrap button, or the user says it is done or cancelled). `wrap.delivery` is ignored for these tabs; `wrap.instructions` still applies.
- Wrap skips the PR, uncommitted and unpushed checks; the Worktree, Leftovers, Branch and sync-main steps do nothing but are recorded as done, so resume is unchanged.
- Several in-place tabs may run at once on the same checkout. The risk of edits colliding is accepted: there is no lock, and the agent is told it shares the checkout and must not revert, stash, reset or reformat files it did not change.
- The Work pane keeps Task, Progress, Screenshots, In progress and Tasks, and hides the branch header, Done, Create PR, Address review, Rebase, Review, the PR section and the tab's PR emoji.
- P10 gets a carve-out: an in-place rexompTab writes the main checkout. The master, ask and trigger guards are unchanged.

[docs/architecture.md](../../../../docs/architecture.md) §7.9, §8; [docs/configuration.md](../../../../docs/configuration.md).
