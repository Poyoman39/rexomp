# Clean merged worktrees

Status: stale (rexomp 0.x only, compatibility removed 2026-12-15).

Status in rexomp 1.0: 0.x only. `rexomp clean` is gone: `/rx-wrap` removes a rexompTab's worktree and the branch rexomp created, `rexomp ls` shows a closed tab and `rexomp respawn` reopens it.

Decided: `rexomp clean` also offers to remove worktrees whose pull request is merged.

- Trigger: `rexomp clean`, after forgetting stale tab links.
- Merged: `gh` reports the pull request of the branch with state `MERGED`.
- Each worktree asks its own y/N confirmation.
- Removes its Rex tab, the worktree and the local branch; the remote branch is untouched.
- Kept, with the reason printed, when it has uncommitted files, unpushed commits, or no upstream.
