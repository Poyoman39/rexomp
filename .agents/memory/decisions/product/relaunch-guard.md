# Relaunch guard

Decided: launching `rexomp` in a Rex session it already set up creates nothing. It focuses the existing main tab and exits. It never duplicates the director, the preview or the session rename.

When the session is marked as set up but its director pane is gone, Rexomp never stops with an error and never blocks on a question: it sets the session up again from the current pane, fixing its own safe stale state (dead tab ids, a reusable preview pane, a drifted tab name) on the way, with one info line. Anything risky (closing a pane running another program, touching worktrees or branches) is never done automatically; Rexomp starts anyway and suggests `rexomp doctor` or `rexomp clean`. For each problem it finds, it says in plain words why it happened and how to fix it.
