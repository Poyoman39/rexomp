# Relaunch guard

Decided: launching `rexomp` in a Rex session it already set up creates nothing. It focuses the existing main tab and exits. It never duplicates the director, the preview or the session rename.

When the session is marked as set up but its director pane is gone, Rexomp does not stop with an error: it explains the state and offers to repair the session from the current pane, or to clean up its own stale state and start over. Cleaning never closes a pane running another program and never touches worktrees or branches. `rexomp doctor`, `rexomp repair` and `rexomp clean` do the same from the command line.
