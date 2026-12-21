# Wrap delivery is a per-project setting

Decided (1.26.0): how a rexompTab delivers work comes from the config key `wrap.delivery`, set per project (`rexomp config set wrap.delivery trunk --project`), not from the brief.

- `pr` (default): commit, push, open a PR; the tab does not wrap itself, it tells the user the PR is open and wraps once it is merged.
- `trunk`: once checks pass, rebase on `origin/main`, merge into `main` with `--no-ff` from the main checkout, push, then wrap.
- `wrap.instructions` (free text, default empty) is appended to the rule. Both render in the rexompTab prompt as `{{delivery}}`.
- A tab wraps only when the task is 100% done, or when the user cancels or abandons it. A brief that says otherwise wins (for example a demo that stays unmerged); briefs write delivery steps only then.
- `/rx-wrap` with `pr`: never close a PR; an open PR blocks `success`; a PR closed without merge means `cancelled` or `error`.
- The `rexomp wrap` binary still refuses unpushed commits, and refuses `success` when the branch has an open or closed PR.
- The wrap summary names where the work landed: PR link and state, commit, or branch.
- A rexompTab spawned with `spawn.worktree = false` ignores `wrap.delivery`: no commit, push or PR, and it wraps only when the user asks ([`no-worktree-mode.md`](no-worktree-mode.md)).
