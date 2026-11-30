# Relaunch guard

Decided for rexomp-next (`docs/architecture.md` §5.4): `rexomp` with no arguments means "take me to my project" and never refuses. With a live master, it focuses the most recently active one and exits. Otherwise, inside Rex it turns the current pane into a master, resuming the last master omp session; outside Rex it creates a session running one. `rexomp master` starts another master on purpose.

## Superseded: rexomp 0.x

Still how rexomp 0.x works, until the cutover to rexomp-next.

Launching `rexomp` in a Rex session it already set up creates nothing. It focuses the existing main tab and exits. It never duplicates the director, the preview or the session rename.

When the session is marked as set up but its director pane is gone, Rexomp never stops with an error and never blocks on a question: it sets the session up again from the current pane, fixing its own safe stale state (dead tab ids, a reusable preview pane, a drifted tab name) on the way, with one info line. Anything risky (closing a pane running another program, touching worktrees or branches) is never done automatically; Rexomp starts anyway and suggests `rexomp doctor` or `rexomp clean`. For each problem it finds, it says in plain words why it happened and how to fix it.
