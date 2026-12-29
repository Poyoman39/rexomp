# Subagents stop with their caller

Decided: when the pane of the agent that started them closes, its running subs are stopped and their blocks closed, without asking.

- Why: a sub runs in no tab. Left alone, it would go on spending with nobody to read its answer, and the user would not see it.
- The core does it, also at its start for callers that closed while it was down.
- **Waiting is not idle.** A caller that waits for a sub looks idle, so `rexomp restart` counts running subs as work to wait for, and `rexomp wrap` refuses while the tab has one, naming it.
- A finished sub stays open for a follow-up until its caller closes, someone stops it, or a new start needs its place.
