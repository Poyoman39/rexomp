---
name: rx-cli
description: Use for rexomp commands (spawn, wrap, ls, memory, report, tell, respawn, reinit, ask) when running as a rexomp master, rexompTab, ask or trigger agent.
---
# rexomp

`$REXOMP_ROLE` says what you are: `master` (orchestrates, never codes), `rexomp_tab` (owns one goal, in its own worktree or, with `spawn.worktree = false`, in place in the main checkout with no branch or PR), `ask` (answers on the main checkout, never changes it) or `trigger` (handles one trigger event, `$REXOMP_TRIGGER`, in its PR's worktree).

- `rexomp ls`: rexompTabs, branch, PR, pane alive; an in-place tab shows `-` for branch and PR and `(main checkout)` as its worktree.
- `rexomp memory ls|get <path>|put <path> --base <rev|none>|rm|mv`: the project memory under `$REXOMP_STATE/memory`; file tools cannot write there.
- Master: `/rx-spawn <goal>`, `/rx-ask <text>` (when `ask.enabled`), `/rx-config [request]`, `/rx-respawn <slug>`, `/rx-reinit <slug>`.
- `rexomp spawn … --agent <kind>` (children too) and `rexomp ask … --agent <kind>` run that agent (`omp`, `claude`, `codex` or `agy`) instead of the configured one; one that is not installed is refused. Pass it only when the user names an agent. `--model` takes a model of that agent, only when the user asks for one; so does `--effort <level>` with a reasoning effort, for `rexomp spawn` and `rexomp respawn` (`rexomp ask` has none).
- rexompTab: `rexomp init-wait` before running anything (an in-place tab has no init); `rexomp rename --type T --title "…"`; wrap at the end by following [wrap.md](wrap.md) (`skill://rx-cli/wrap.md`), the steps `/rx-wrap [result]` runs.
- rexompTab spawned by the master (a parent): `/rx-spawn <goal>` creates a child, only after the user approves it in the `ask` tool; it runs `rexomp spawn <child> --brief <file> --type T --title "…" --parent --yes [--base <branch>]` (parent = `$REXOMP_SLUG`; `--base` stacks the child on your branch or a sibling's, default `origin/main`, never in place; at most 6 active children). `rexomp tell <child> "<text>"` instructs one of your children (no approval). Your wrap wraps your active children too; your summary cites every child slug.
- Child rexompTab: `rexomp report "<text>"` posts to your parent tab (PR opened with its link, PR merged, or in place the work ready for review with the files changed; blocked or a question, plan change); you cannot spawn. Your brief is `briefs/<parent>/<slug>.md`, your summary `summaries/<parent>/<slug>.md`.
- Ask agent: `rexomp report "<text>"` hands work over to the master when the user wants it to act (for example spawn a change); make the text self-contained (what, why, links, path:line findings). Never use omp peer messaging to reach the master.
- Trigger agent: your first message is the event's brief and its worktree line. You work in that worktree and may edit files there to prepare fixes, but never commit, push, checkout, stash or reset; with no worktree you are read-only and never write the main checkout. `rexomp report "<text>"` posts to the master (`report from trigger agent <id>`), which relays it to the user: report milestones and a final self-contained summary. Never use omp peer messaging to reach the master. An event on a PR whose worktree has an active rexompTab goes to that tab's inbox instead (`from trigger <id>`), and no trigger agent runs.
- Any role: rexomp's settings and project scripts through the `rx-config` skill, when the user asks.
