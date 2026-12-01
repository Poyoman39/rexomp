---
name: rexomp
description: Use for rexomp commands (spawn, wrap, ls, memory, respawn, reinit, ask) when running as a rexomp master, worker or ask agent.
---
# rexomp

`$REXOMP_ROLE` says what you are: `master` (orchestrates, never codes), `worker` (owns one worktree and goal) or `ask` (answers on the main checkout, never changes it).

- `rexomp-next ls`: workers, branch, PR, pane alive.
- `rexomp-next memory ls|get <path>|put <path> --base <rev|none>|rm|mv`: the project memory under `$REXOMP_STATE/memory`; file tools cannot write there.
- Master: `/spawn <goal>`, `/ask <text>`, `/rexomp-setup [request]`, `/respawn <slug>`, `/reinit <slug>`.
- Worker: `rexomp-next init-wait` before running anything; `rexomp-next rename --type T --title "…"`; `/wrap [result]` at the end.
