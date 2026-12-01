# Finish, Create PR and Delete in the Work pane

Decided: the Work pane of a worktree tab has three more buttons, next to `Rebase`.

- `Finish` (`f`), always shown: sends `/rexomp:finish` to the tab's `Agent` pane, the same way `Rebase` sends its prompt (same lookup, same "No agent pane in this tab" error).
- `Create PR` (`p`): replaces `Open PR` once the pull request lookup has answered and found none. It sends "Push this branch and open a pull request for it with gh pr create, then tell me its URL." to the agent. Before the lookup answers, neither PR button is shown, so `p` never creates a duplicate PR.
- `Delete` (`d`), always shown: asks a confirmation with the preview's confirm modal (shared in `ui::confirm`). On yes it refuses, with a red status line, when the worktree has uncommitted files or unpushed commits, or when it has no upstream and commits ahead of main (the checks of `rexomp clean`, except that a branch with no upstream and nothing ahead of main is safe). Otherwise it removes the worktree, deletes the local branch with `git branch -D` (the remote branch stays) and closes the tab last, because closing the tab kills the Work pane. The git commands run with `-C <main checkout>`, never from the worktree being removed.

`f`, `p` and `d` were free in the Work pane; `p` keeps its meaning (the pull request).
