---
name: rx-cli
description: Use for rexomp commands (spawn, wrap, ls, memory, respawn, reinit, ask) when running as a rexomp master, rexompTab or ask agent.
---
# rexomp

`$REXOMP_ROLE` says what you are: `master` (orchestrates, never codes), `rexomp_tab` (owns one worktree and goal) or `ask` (answers on the main checkout, never changes it).

- `rexomp ls`: rexompTabs, branch, PR, pane alive.
- `rexomp memory ls|get <path>|put <path> --base <rev|none>|rm|mv`: the project memory under `$REXOMP_STATE/memory`; file tools cannot write there.
- Master: `/rx-spawn <goal>`, `/rx-ask <text>`, `/rx-config [request]`, `/rx-respawn <slug>`, `/rx-reinit <slug>`.
- rexompTab: `rexomp init-wait` before running anything; `rexomp rename --type T --title "…"`; `/rx-wrap [result]` at the end.
- Any role: rexomp's settings and project scripts through the `rx-config` skill, when the user asks.
