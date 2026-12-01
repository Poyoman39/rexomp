# Linked pull request on tickets

Decided: a ticket row in the Issues panel ends with a compact summary of its linked pull request, for example `#471 open · review ✓ · checks ✔` (review: `✓` approved, `✗` changes requested, nothing otherwise; checks: `✔` passing, `✖` failing, `…` pending, nothing when the pull request has no checks). Checks come from `statusCheckRollup` of `gh pr view`, the same as the Work pane. No linked pull request shows nothing.

- GitHub issue: the first pull request GitHub links as closing the issue (`closedByPullRequestsReferences`).
- Notion ticket: the pull request of the branch whose `git config branch.<branch>.rexomp-ticket` is the ticket URL.

Both are read by the background refresh, like the rest of the panel (see [`../tech/responsive-ui.md`](../tech/responsive-ui.md)).
Linked pull request lookups are cached per branch or pull request URL for `preview.pr_cache_seconds`, the same duration as the worktree's own pull request cache.
