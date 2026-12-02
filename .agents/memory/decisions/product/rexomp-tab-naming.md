# rexompTab naming

Decided for rexomp 1.4: the unit `/rx-spawn` opens (goal, branch, git worktree, Rex tab and omp agent, identified by its slug) is a rexompTab; "rxTab" is an accepted short alias. It replaces "worker".

Rejected names:

- `worker` and `task`: both collide with notions developers and omp already use (thread workers, omp tasks and task subagents).
- `rxsub` and other `sub` names: collide with omp subagents.
- `lane` and `mission`: describe the work, not the unit rexomp manages.

A rexompTab still exists when its Rex tab is closed: `rexomp ls` shows it and `rexomp respawn` reopens its tab.
