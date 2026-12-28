# Report screenshots in the Work pane

Decided for rexomp 1.0: unchanged; the Work pane's Screenshots section (`builtin:rexomp_tab.screenshots`) lists the `.png`, `.jpg` and `.jpeg` paths of the agent's last `write agent://…`.

With Claude Code, Codex and agy, which send no such report, the section lists the images named in the agent's last reply that mentions some ([`claude-code-parity.md`](../tech/claude-code-parity.md)).

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: worktree agents save the screenshots of their check in the system temp dir (`/tmp`) and put their full paths in their report message (the `write agent://<pid>` content). The worktree's Work pane reads the `.png`, `.jpg` and `.jpeg` paths of the agent's latest report from its omp session file and lists them by file name in a "Screenshots" section, hidden when there are none. Selecting one opens it with `open`.
