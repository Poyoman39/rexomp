---
description: Finish this rexomp worker - summary, ping master, remove worktree, close its tab
argument-hint: [success|cancelled|error]
---
Wrap up this rexomp worker. Result given by the user (may be empty): $ARGUMENTS

1. Check with bash that `$REXOMP_ROLE` is `worker`. If not, stop and say `/rx-wrap` is only for rexomp workers.
2. Check the work has landed the way this project delivers work (its rules and the brief say how: a merged PR, a push to the default branch, a local merge…). If the project uses PRs, run `gh pr view --json number,url,state`: never close a PR; an open PR blocks `success`; a PR closed without merge means `cancelled` or `error`.
3. Pick the result: the user's value above if given (success, cancelled or error); otherwise `success` if the goal was achieved and the work has landed, `cancelled` if the user abandoned or redirected the goal, `error` if it could not be done.
4. Write the summary in English with `rexomp memory put "summaries/$REXOMP_SLUG.md" --base none`, content on stdin (if it exists, `rexomp memory get` it first and pass its rev). First line: `Result: <result>`. Then at most 5 short paragraphs:
   1. Goal.
   2. What was done.
   3. Decisions and why.
   4. Where the work landed (PR link and state, commit, or branch).
   5. What remains.
   End with a line `omp session: <id>` using `$PI_SESSION_ID`, so the session can be resumed.
5. Run `rexomp wrap --result <result>`. On success it removes the worktree and the local branch (the remote branch and any PR stay), pings the master and closes this tab, so say nothing after it.
   If it refuses (exit 2: uncommitted changes, unpushed commits, or a PR not merged with `success`), show why and ask the user what to do. Unpushed commits must be pushed where the project delivers work: a local merge into the default branch still needs a push when the repo has a remote. Never discard, stash, reset or force-remove work on your own.
