# Behind-main count and rebase

Decided for rexomp 1.0: the Work pane's branch line shows `↓N` when the branch is behind its base, and a `Rebase` button (`b`), shown only then, asks to confirm and sends "Rebase this branch on <base> and resolve any conflicts." to the rexompTab's agent.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: every worktree tab shows how many commits the branch is behind the local main branch (the first worktree's branch) as `↓N` on the branch line in the Work pane and next to the diffstat in the preview's worktree list, only when the count is greater than zero. The count is computed with `git rev-list --count HEAD..<main>` with no fetch or origin/HEAD. Main tab and main worktree show nothing.

Both the Work pane and the preview's worktree panel have a `Rebase` button, labelled `Rebase` with key `b` (`r` is Address review), shown only when the behind count is greater than zero. Clicking the button sends the prompt "Rebase this branch on <main> and resolve any conflicts." to the agent pane of the worktree's tab; if no agent pane exists (the tab was opened before this change, or never had one), the action reports the error "No agent pane in this tab". When a worktree tab opens, its agent pane is labelled `Agent`.
