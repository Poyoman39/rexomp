# dinoculus

Decided: code review happens in dinoculus, a small native app written in Rust with GPUI (Zed's UI framework). It shows a diff, collects comments on its lines and hands them back in one submission. It reviews either a rexompTab's worktree, where comments go to the rexompTab's agent, or a GitHub PR, where they become a GitHub review.

- Name: dino + Latin *oculus*, "dinosaur eye", a nod to Rex.
- Speed and a clean GitHub-review look come first; it is mouse-first, with nothing to learn beyond arrows, Enter and Esc.
- Layout: comments and GitHub review threads appear as cards in a right side panel, not inline. Threads can be answered from their card. Clicking a line opens a comment box under it, and gutter markers jump between a line and its card. Changed images (png, jpg, jpeg, gif, webp, svg) are previewed old beside new.
- Viewer only: dinoculus knows nothing of git, GitHub or rexomp. It starts as `dinoculus --load '<cmd>' --submit '<cmd>'`. The load command prints one JSON object (version, title, mode, refs, link, diff, threads, images), run at start and on Refresh. The submit command reads the comments and thread replies as JSON on stdin and prints one status line.
- rexomp is the adapter: `rexomp review [slug | worktree path | PR URL]` (default: `REXOMP_SLUG`, else the rexompTab holding the current directory; the Work pane's Review button, `v`) starts dinoculus detached with the hidden `rexomp _review-load <target>` and `rexomp _review-submit <target>`. When `dinoculus` is not on `PATH`, it falls back: a PR URL opens the PR's files page in the browser, a worktree opens in the configured editor, and it prints one line naming the install command and what it opened instead.
  - Worktree: the diff since the merge base with the rexompTab's base (the Work pane's base), untracked files included; the threads and link of the branch's PR when there is one, nothing on any gh failure. Comments go to the agent as one line, the way the Work pane's `send_to_agent` sends: `rex block send` then Enter, or an inbox message asking the master to respawn the rexompTab and run it when its agent pane is gone.
  - PR URL: `gh pr diff`, the threads from GraphQL, and the comments as one `addPullRequestReview` with the chosen event (Comment or Request changes).
  - Thread replies are posted with `addPullRequestReviewThreadReply` in both modes.
  - Images: each side is a file path or null, null above 20 MB or when a fetch fails, which never fails the load. Old sides (and the PR's new side) are cached under `$STATE/cache/dinoculus/<sha>/<path>`, fetched with `git show` or GitHub's contents API.
  - GitHub calls live in the gh port (`rexomp-gh`), git calls in the git port, every one under a deadline.
- Agent message: one line, since a newline would submit early through `rex block send`: `Apply these review comments from dinoculus: <path>:<line> \`<quoted line, trimmed>\` <comment> · <path>:<line> …`, whitespace collapsed to single spaces. Removed lines read `<path>:<old line> (removed)`.
- No MCP for now: MCP serves calls from an agent to a tool, not loading and publishing a human's review. It would also need a bridge from the server to the window and an omp config entry for every user.
- Own repo: https://github.com/Poyoman39/dinoculus, installed with `cargo install --git https://github.com/Poyoman39/dinoculus --locked`, not released or packaged with rexomp. Kept out of rexomp so GPUI stays out of its `Cargo.lock`, build, tests, CI and release. No rexomp crate depends on a dinoculus crate or `gpui` (checked by `tests/dependency_rules.rs`), and dinoculus depends on no rexomp crate.
- Load format: the load JSON carries an integer `version` (now 1); dinoculus treats a missing one as 1 and fails the load on a newer one, asking to update dinoculus.
- `rexomp doctor` shows the dinoculus version, or `not installed (optional, for rexomp review)`; never counted as a problem.
- License: LGPL-3.0-only, like rexomp.
