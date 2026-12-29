# Subagents stop with their caller

Decided: when the pane of the agent that started them closes, its running subs are stopped and their blocks closed, without asking.

- Why: a sub runs in no tab. Left alone, it would go on spending with nobody to read its answer, and the user would not see it.
- The core does it, also at its start for callers that closed while it was down.
- **Waiting is not idle.** A caller that waits for a sub looks idle, so `rexomp restart` counts running subs as work to wait for, and `rexomp wrap` refuses while the tab has one, naming it.
- **A finished or failed sub closes 15 s after its end**, like every other finished pane, also when it shows beside its caller (2026-12-29). `rexomp sub send` reopens it from its session.
  - Why: keeping it is useless to the user, and each one left open holds about 300 MB.
  - It stays only in its own tab, where the user moved it on purpose, while it works again because the user typed in it, or with a message on its way; then 15 s from the last use. There is no setting.
  - It replaces 5 minutes, which being shown extended (1.63.1).
- An agent that stopped on an error has failed: its caller gets one ping with the error. Before, it counted as blocked, never closed, and its caller waited for nothing.
