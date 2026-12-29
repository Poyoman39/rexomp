# Subagents stop with their caller

Decided: when the pane of the agent that started them closes, its running subs are stopped and their blocks closed, without asking.

- Why: a sub runs in no tab. Left alone, it would go on spending with nobody to read its answer, and the user would not see it.
- The core does it, also at its start for callers that closed while it was down.
- **Waiting is not idle.** A caller that waits for a sub looks idle, so `rexomp restart` counts running subs as work to wait for, and `rexomp wrap` refuses while the tab has one, naming it.
- A finished sub stays open for a follow-up until its caller closes, someone stops it, a new start needs its place, or 5 minutes have passed since its end (2026-12-29).
  - Why 5 minutes: each finished sub left open holds about 300 MB (three Claude Code ones measured at 880 MB), up to 5 per caller, and `rexomp sub send` reopens a closed one from its session.
  - It does not close while the user looks at it or works in it, nor with a message on its way. The 5 minutes then count from the last use. There is no setting.
