# Dashboard buttons for the rx commands

Decided: the omp slash commands `/rx-*` are hard to discover, so the useful ones get dashboard buttons. Where a button already did the job, it was retargeted instead of duplicated.

- Work pane: `Reinit` (`i`, kind `start`) sends `/rx-reinit` to the worker's agent after a confirmation. It shows only while the worktree's init failed (`builtin:worker.task` meta `init_failed`).
- `worktrees` template: on a row without a tab (`tab == 'closed'`), `t` is `Respawn` (runs `rexomp respawn <slug>` from the dashboard) instead of `Open tab`, which can only fail there. The two row buttons share `t` with exclusive `when`s; a row button whose `when` is false is hidden.
- `actions` template, a buttons bar for the top of the master view: `Ask` (`a`) sends `/rx-ask` and `Settings` (`s`) sends `/rx-config` to the master agent's pane (`builtin:master` meta `block`); `Customize` (`e`) is the `edit_dashboard` action, what `e` and an empty `/rx-dashboard` already did. A slash command must be typed into the agent's pane: `send_to_master` posts an inbox message, which runs none.
- No text input exists in the dashboard, so `Ask` sends a bare `/rx-ask`; on an empty question the master asks the user what to ask.
