# Subagent panes

Status in rexomp 1.0: the 0.x extension and `omp-plugin/` dir are gone; the 1.0 extension is `omp-extension/`, written to `$XDG_DATA_HOME/rexomp/omp/`.

Decided for rexomp (`docs/architecture.md` §13.2): subagent views and the onboarding pane stack in one narrow column right next to the anchor agent pane, in master and rexompTabs alike, left of the band (dashboard or Work pane); the anchor and the band keep their full height, with services and the init below the band, right of the agent column. Ask panes (`/rx-ask`, `/rx-config`, `/rx-dashboard`) are the exception: they stack in the anchor's own column, above the anchor, which then keeps half of that column's height while they share the other half equally. The column is 18% of the tab width by default (`ui.subagent_pane_percent`, 10 to 50), never under 30 columns and at most 50% of the tab. Only subagent panes are reused: an ask pane is never handed to a subagent, nor the reverse. The panes are planned from block IDs by the layout planner, reused within 12 s and closed 15 s after done; closing one keeps the column for the others.

Decided for rexomp 1.5: `ui.subagent_layout` chooses where subagent views open: `column` (the column above), `top` (side by side in a strip about 6 rows high, at most half the tab, directly above the anchor and as wide as it; ask panes then stack below the anchor in its column, still sharing half its height, and the onboarding pane goes to the right area with services and the init, under the band, which keeps its full height) or `auto`, the default: `top` in tabs under 200 columns, `column` otherwise or when the width is unknown. A tab Rex has not shown yet reports 80x24 for the anchor, which counts as unknown, so a rexompTab opened in the background still gets the column on a wide screen. Only an anchor without subagent or ask panes in its column takes that choice; once it has some, their place wins, so resizing the tab or changing the setting never moves open panes.

Decided for rexomp 1.10: service panes (Work pane Tasks, the dashboard's tasks, an agent's named bash calls through `rexomp term`) get their own command column, right of the agent column (or strip) and left of the right area, where the band keeps its full height with the init (and onboarding in `top`) under it: `[ anchor | agent column | command column | band / init ]`. Further services stack top to bottom in that column. The anchor's column, the command column and the right area share the width left by the agent column equally. The omp extension blocks an agent's own `rex split` bash calls (they stacked a test run under the agent pane, outside the planner) and points the agent to a named bash call, which opens a service pane in the command column. Rows written before keep their recorded column: an old service row in R stays in the right area.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided for rexomp 0.x: every omp that rexomp launches (the director tab, worktree tabs, setup) loads a small omp extension, embedded in the binary, written next to the plugin folder (`omp-plugin/rexomp-extension`) at each launch and passed with `-e <dir>`. Its hooks act only in subagent sessions (`ctx.agent.kind === "sub"`, not the `advisor`) when `REX_BLOCK` is set, so they cover task subagents and `/vibe` worker sessions alike.

- `agent_start`, first time for a session: `rex split` without focus, sized by `work.subagent_pane_percent` (default 30), in the right column of the tab so the launching pane keeps its full height. The split goes below the tab's `Work` pane; with no `Work` pane, below an existing subagent pane of the tab; with neither, to the right of the launching pane. The pane is labelled `<agent id> · ● working`, running `rexomp view <transcript>`. The transcript is `ctx.sessionManager.getSessionFile()`; `rexomp view` prints it and follows it live. The new block id is kept per session id.
- `agent_start` again: the pane is renamed `<agent id> · ● working`.
- `agent_end`: renamed `<agent id> · ○ idle`.
- `session_shutdown`: the pane is closed.

A finished task subagent therefore stays as an idle pane until omp parks it after `task.agentIdleTtlMs`. The hooks never wait for `rex`: calls are fire-and-forget, errors are ignored, and a rename or close waits for the pending split so it targets the new block.
