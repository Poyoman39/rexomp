# Worktree current task

Decided for rexomp 1.0: a dashboard row's `activity` column shows what the rexompTab's agent is doing, as the omp extension reports it, and the Work pane's Progress section lists the agent's todo with the in-progress item in bold yellow.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: a Worktrees panel row of a working agent, under the `Working` heading, shows `· <task>` after its branch name, where the task is the `in_progress` item of the agent's todo. No in-progress item: the branch name alone. The task is shortened with `…` so the row stays on one line; the other parts of the row stay whole. Widths are display widths.
