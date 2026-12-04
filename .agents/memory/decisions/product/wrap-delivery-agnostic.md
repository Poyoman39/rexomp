# Wrap is delivery-agnostic

Decided: rexomp's prompts and `/rx-wrap` do not assume work goes through a pull request. How a project delivers work (a merged PR, a push to the default branch, a local merge…) comes from that project's own rules (its AGENTS.md) and the rexompTab's brief.

- A rexompTab wraps, or suggests wrapping, when the work has landed the way its project delivers it, or when the work is cancelled or abandoned (`self-wrap.md`).
- PR handling in `/rx-wrap` applies only when the project uses PRs: never close a PR; an open PR blocks `success`; a PR closed without merge means `cancelled` or `error`.
- The `rexomp wrap` binary still refuses unpushed commits, and refuses `success` when the branch has an open or closed PR. A branch with no PR passes the PR check; the unpushed check is then the guard, so commits must reach a remote, or the base branch when the repo has no remote.
- The wrap summary names where the work landed: PR link and state, commit, or branch.
