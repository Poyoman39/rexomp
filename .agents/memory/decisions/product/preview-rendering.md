# Preview rendering

Decided: the `rexomp` binary renders the right-hand preview itself, as a terminal UI in one pane. It does not split the preview into one pane per source.

The preview is interactive, with the keyboard and the mouse: it selects worktrees and tickets and runs actions on them (open, create, remove a worktree; open a ticket, start work on it). Actions that can lose work, such as removing a worktree, ask for a confirmation first.

Selecting a row shows its actions as clickable buttons at the bottom of the panel, each with its key: a ticket can be opened in the browser or started as a worktree; a worktree can be opened in its tab or in the editor, its ticket and pull request opened when known, and it can be removed after a confirmation.
