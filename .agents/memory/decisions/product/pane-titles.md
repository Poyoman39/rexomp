# Pane titles

Decided: every pane rexomp opens states its kind in its Rex title as `<Type>: <title>`.

- `Rexomp:` only for panes running the rexomp binary: the dashboard panes beside the master (`Rexomp: <pane>`) and the Work pane (`Rexomp: Work`).
- omp agents and commands use their own type word: `Master: <project>`, `rexompTab: <slug>`, `Subagent: <agent>` (`Subagent: <title>` for one the user defined, [`subagents-panel.md`](subagents-panel.md)), `Run: <label>` for command panes (`rexomp term`, dashboard buttons with `pane = true`), `Dashboard agent: …` (also for the template upgrade tab).
- Panes already typed keep their title: `Ask: …`, `Config: …`, `Init` / `Init (retry N)`, `Onboarding`, `Preview: …`.

The rexompTab's Rex tab label stays `[Type] Title` ([`one-tab-per-worktree.md`](one-tab-per-worktree.md)).

Why: the panes looked alike, so the user could not tell them apart and closed the master by mistake.
