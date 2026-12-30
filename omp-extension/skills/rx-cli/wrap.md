# Wrap a rexompTab

Follow these steps when the user runs `/rx-wrap [result]`, or on your own when the work has landed the way this project delivers it, or when the user says the work is cancelled or abandoned. No slash command is needed. The delivery comes from the project's `wrap.delivery` (in your system prompt) unless the brief says otherwise.

An in-place tab works in the main checkout with no worktree, branch or PR: your system prompt says so (`spawn.worktree = false`), and `rexomp ls` shows `(main checkout)` as its worktree. It wraps only when the user asks (`/rx-wrap`, the Wrap button, or saying the work is done or cancelled), and `wrap.delivery` does not apply.

1. Check with bash that `$REXOMP_ROLE` is `rexomp_tab`. If not, stop and say wrapping is only for rexompTabs.
2. Check the work has landed the way this project delivers it (an in-place tab skips this step: its changes stay uncommitted for the user). With `pr`, run `gh pr view --json number,url,state`: never close a PR; an open PR blocks `success` (the wrap happens once it is merged); a PR closed without merge means `cancelled` or `error`. With `trunk`, the branch is merged into `main` and pushed.
3. Pick the result: the one the user gave (`/rx-wrap <result>` or in the conversation), if any (success, cancelled or error); otherwise `success` if the goal was achieved and the work has landed, `cancelled` if the user abandoned or redirected the goal, `error` if it could not be done.
4. If this tab has active children (`rexomp ls`), its wrap cascades: the same `rexomp wrap` wraps them first. Every check runs on this tab and each active child before anything changes (summary, PR, uncommitted or unpushed work, hooks), and one refusal lists every problem and changes nothing. A child with a summary wraps with its own result; one without wraps `cancelled` with a generated summary. Tell the user which children are still active and what will happen to each before going on.
5. Write the summary in English with `rexomp memory put "<summary path>" --base none`, content on stdin (if it exists, `rexomp memory get` it first and pass its rev). The path is `summaries/$REXOMP_SLUG.md`, or `summaries/<parent>/$REXOMP_SLUG.md` when your system prompt names a parent tab. First line: `Result: <result>`. Then at most 5 short paragraphs:
   1. Goal.
   2. What was done.
   3. Decisions and why.
   4. Where the work landed (PR link and state, commit, or branch). In place: the changes are uncommitted in the main checkout; list the files you touched.
   5. What remains.
   A tab with children must cite each child's slug (all of them, wrapped or not), with what it did; the wrap refuses a summary that misses one.
   Name an image by the absolute path of its file, never by its token.
   End with a line `omp session: <id>`, whatever the agent, so the session can be resumed. Read the id first with `echo "${ANTIGRAVITY_ROOT_CONVERSATION_ID:-${CODEX_SESSION_ID:-${CLAUDE_CODE_SESSION_ID:-$PI_SESSION_ID}}}"`: each agent sets its own variable, and an earlier id is wrong once the user changed conversation.
6. Run `rexomp wrap --result <result>`. On success it removes the worktree and the local branch (the remote branch and any PR stay), pings the master (a child's wrap pings its parent tab instead) and closes this tab, so say nothing after it. For an in-place tab it does not touch git: it only records the wrap, pings and closes the tab.
   If it refuses (exit 2: uncommitted changes, unpushed commits, a PR not merged with `success`, or a child slug missing from the summary; in place, only the summary or a child slug), show why and ask the user what to do. Unpushed commits must be pushed where the project delivers work: a local merge into the default branch still needs a push when the repo has a remote. Never discard, stash, reset or force-remove work on your own.
