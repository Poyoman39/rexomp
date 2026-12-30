# Ask and dashboard agents in their own tab

Decided: the ask agent (`/rx-ask`, `rexomp ask`) and the dashboard agent (`/rx-dashboard`, `rexomp dashboard edit`, the Edit button or `e`, and the automatic template upgrade) each open in their own Rex tab, at the end of the caller's session, on the main checkout. No worktree, no Work pane, no dashboard, and the tab is the user's to close. rexomp records the dashboard agent only to reopen it after a restart of Rex ([`rex-restore.md`](../tech/rex-restore.md)). The setup agent (`/rx-config`) stays a pane stacked above the master.

Decided: the tab takes focus when the user invoked it (ask, dashboard edit). The template-upgrade tab opens without focus and closes itself after a successful apply with every template upgraded (env `REXOMP_UPGRADE_TAB`). The agent's own subagents and services open inside its tab. The tabs stay open when the master's omp quits.

Decided: the dashboard agent can open a preview pane on its right, inside its tab: `rexomp dashboard show [--view master|rexomp_tab] [--slug s]`. It runs `rexomp dashboard run --staging`, which draws the staged copy and reloads on every write, or the live files while `.staging/` is absent. The agent opens it when it has a staged change to show, or when the user asks. Running `show` again replaces the pane. It stays after apply.

Known limits of the preview:

- Buttons that send to the anchor agent (Ask, for example) go to the dashboard agent, because the preview is anchored there.
- `.staging/` is never removed, `apply` included. So after apply the preview keeps showing the staged copy. It is identical to the live files right after apply, but a later manual edit of the live files is not shown.
