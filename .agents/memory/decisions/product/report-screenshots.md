# Report screenshots in the Work pane

Decided: worktree agents save the screenshots of their check in the system temp dir (`/tmp`) and put their full paths in their report message (the `write agent://<pid>` content). The worktree's Work pane reads the `.png`, `.jpg` and `.jpeg` paths of the agent's latest report from its omp session file and lists them by file name in a "Screenshots" section, hidden when there are none. Selecting one opens it with `open`.
