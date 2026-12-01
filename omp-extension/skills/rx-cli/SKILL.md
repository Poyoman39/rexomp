---
name: rx-cli
description: Use for rexomp commands (spawn, wrap, ls, memory, respawn, reinit, ask) when running as a rexomp master, worker or ask agent.
---
# rexomp

`$REXOMP_ROLE` says what you are: `master` (orchestrates, never codes), `worker` (owns one worktree and goal) or `ask` (answers on the main checkout, never changes it).

- `rexomp-next ls`: workers, branch, PR, pane alive.
- `rexomp-next memory ls|get <path>|put <path> --base <rev|none>|rm|mv`: the project memory under `$REXOMP_STATE/memory`; file tools cannot write there.
- Master: `/rx-spawn <goal>`, `/rx-ask <text>`, `/rx-config [request]`, `/rx-respawn <slug>`, `/rx-reinit <slug>`.
- Worker: `rexomp-next init-wait` before running anything; `rexomp-next rename --type T --title "…"`; `/rx-wrap [result]` at the end.
- Any role: rexomp's settings and project scripts through the `rx-config` skill, when the user asks.
