# PR feedbacks panel

Decided: the rexompTab's Work pane includes a `PR feedbacks` panel after the children panel. The panel lists one row per review thread on the linked pull request, plus one row per PR review with state CHANGES_REQUESTED and non-empty body. The panel is hidden when the rexompTab has no linked PR or no feedback; visibility is data-driven and updated within the 60 s `rexomp_tab.pr` refresh, with no Show button (the github.pr_review trigger is unchanged).

- Each row's status is: thread isResolved → resolved; else isOutdated → outdated; else blocking if the first comment's pullRequestReview.state is CHANGES_REQUESTED or any comment starts with a pullpo `blocking` badge; else answered if the last comment's author login equals the viewer login; else open. Rows ordered: blocking, open, answered, outdated, resolved (source order within each status). Bots are shown.
- Header: `PR feedbacks · <open> open / <total>` (open counts rows with status open or blocking; total counts all rows).
- Each row displays icon (● open, ↩ answered, ✓ resolved, ◌ outdated, ✖ blocking) with status text styled by status (open yellow, answered blue, resolved green, outdated dark-gray, blocking red), author (`@login`), place (`path:line`, `path` alone, or empty for a review row), text (last comment body whitespace-collapsed), and age.
- Row actions: Enter or `g` (browser) opens the thread or review in the browser. `z` (editor) opens the file at the line in the editor when file exists. `f` (Fix) sends the thread to the rexompTab's agent pane with a Fix message to prepare uncommitted local changes, or post a short, polite, factual reply on the thread if the comment does not apply, ending with the line `sent by Hercode Poirot via Rexomp`; never commit, push, or resolve the thread. No Resolve or Reply action, no row number keys.
- Data: the existing `rexomp_tab.pr` source (60 s refresh) extends its one `gh api graphql` query, so no extra GraphQL quota.

[docs/architecture.md](../../../../docs/architecture.md) §17.3.
