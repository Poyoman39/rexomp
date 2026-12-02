# Worktree groups

Decided for rexomp 1.0: the dashboard's active panel groups rexompTabs by state, in this order: `Working`, `Waiting`, `Finished`, `Open`, `No tab`, `Removing` (`rexomp-tui/src/default.toml`). An empty group is not shown.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: the preview's Worktrees panel groups its rows by state under headings, in this order: `Working` (the agent is running a turn), `Waiting` (the agent is waiting for the user), `Finished` (the agent reported), `Open` (the tab is open, no known agent state), `No tab`, `Removed` (the worktree no longer exists). A group with no rows is not shown. Inside a group, rows keep the panel's usual order.

The headings look like the Issues panel's headings, yellow and bold at the panel's left edge, and the rows under them are indented the same way as issue rows. Since the heading names the state, a row no longer shows its state word; a working row still shows `· <task>`. Headings are not selectable: the keyboard and the mouse skip them, as in the Issues panel.
