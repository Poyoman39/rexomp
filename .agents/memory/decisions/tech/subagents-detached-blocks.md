# Subagents run in detached Rex blocks

Decided ([`mixed-subagents.md`](../product/mixed-subagents.md)): a sub is a normal interactive agent, started by the same launchers as the others, in a detached Rex block: alive in the caller's session, in no tab. It is not a headless run (`-p`). The hidden `rexomp _sub <id>` is what the block runs.

Why, from a study on the four real programs:

- the start command returns at once, while a headless run keeps the caller's shell open, and each harness treats a long silent command differently (Codex polls it, Claude Code and omp have time limits);
- a question shows as `blocked` and the user can answer it in the pane; a headless run cannot ask;
- a follow-up is a message to a living agent, not a new process;
- the pane can be shown, hidden or moved to a tab at any time.

The cost is accepted: about 280 to 400 MB per idle sub, and a dialog of the harness (Claude Code's folder trust) can wait in a pane nobody looks at. It is reported as blocked.

So subs exist only in Rex: `rexomp sub` refuses outside it.
