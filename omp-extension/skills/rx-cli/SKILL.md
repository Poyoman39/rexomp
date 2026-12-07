---
name: rx-cli
description: Use for rexomp commands (spawn, wrap, ls, memory, report, tell, respawn, reinit, ask) when running as a rexomp master, rexompTab or ask agent.
---
# rexomp

`$REXOMP_ROLE` says what you are: `master` (orchestrates, never codes), `rexomp_tab` (owns one worktree and goal) or `ask` (answers on the main checkout, never changes it).

- `rexomp ls`: rexompTabs, branch, PR, pane alive.
- `rexomp memory ls|get <path>|put <path> --base <rev|none>|rm|mv`: the project memory under `$REXOMP_STATE/memory`; file tools cannot write there.
- Master: `/rx-spawn <goal>`, `/rx-ask <text>`, `/rx-config [request]`, `/rx-respawn <slug>`, `/rx-reinit <slug>`.
- rexompTab: `rexomp init-wait` before running anything; `rexomp rename --type T --title "…"`; wrap at the end by following [wrap.md](wrap.md) (`skill://rx-cli/wrap.md`), the steps `/rx-wrap [result]` runs.
- rexompTab spawned by the master (a parent): `/rx-spawn <goal>` creates a child, only after the user approves it in the `ask` tool; it runs `rexomp spawn <child> --brief <file> --type T --title "…" --parent --yes [--base <branch>]` (parent = `$REXOMP_SLUG`; `--base` stacks the child on your branch or a sibling's, default `origin/main`; at most 6 active children). `rexomp tell <child> "<text>"` instructs one of your children (no approval). Your wrap wraps your active children too; your summary cites every child slug.
- Child rexompTab: `rexomp report "<text>"` posts to your parent tab (PR opened with its link, PR merged, blocked or a question, plan change); you cannot spawn. Your brief is `briefs/<parent>/<slug>.md`, your summary `summaries/<parent>/<slug>.md`.
- Ask agent: `rexomp report "<text>"` hands work over to the master when the user wants it to act (for example spawn a change); make the text self-contained (what, why, links, path:line findings). Never use omp peer messaging to reach the master.
- Any role: rexomp's settings and project scripts through the `rx-config` skill, when the user asks.
