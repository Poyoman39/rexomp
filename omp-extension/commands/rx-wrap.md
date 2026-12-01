---
description: Finish this rexomp worker - summary, ping master, remove worktree, close its tab
argument-hint: [success|cancelled|error]
---
Wrap up this rexomp worker. Result given by the user (may be empty): $ARGUMENTS

1. Check with bash that `$REXOMP_ROLE` is `worker`. If not, stop and say `/rx-wrap` is only for rexomp workers. A worker with an open PR is not done (reviews may still come): `success` needs the PR merged, or no PR at all.
2. Run `gh pr view --json number,url,state` in this worktree.
   - MERGED: fine.
   - OPEN: keep it open (never close a PR). If the result is `success` (the user's, or yours at step 3), stop here and tell the user the PR is not merged yet, so the worker stays until it is; `cancelled` and `error` may wrap with the PR still open.
   - CLOSED without merge: `success` is refused; use `cancelled` (or `error`).
   - No PR: say so.
3. Pick the result: the user's value above if given (success, cancelled or error); otherwise decide from this session: `success` if the goal was achieved (PR merged, or the task done without a PR), `cancelled` if the user abandoned or redirected the goal, `error` if it could not be done.
4. Write the summary in English with `rexomp-next memory put "summaries/$REXOMP_SLUG.md" --base none`, content on stdin (if it exists, `rexomp-next memory get` it first and pass its rev). First line: `Result: <result>`. Then at most 5 short paragraphs:
   1. Goal.
   2. What was done.
   3. Decisions and why.
   4. PR link and state.
   5. What remains.
   End with a line `omp session: <id>` using `$PI_SESSION_ID`, so the session can be resumed.
5. Run `rexomp-next wrap --result <result>`. On success it removes the worktree and the local branch (the remote branch and any PR stay), pings the master and closes this tab, so say nothing after it.
   If it refuses (exit 2: uncommitted changes, unpushed commits, or a PR not merged with `success`), show why and ask the user what to do. Never discard, stash, reset or force-remove work on your own.
