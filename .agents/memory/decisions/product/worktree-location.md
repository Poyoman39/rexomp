# Worktree location

Decided for rexomp 1.0 (`docs/architecture.md` §7.3): `worktree.location` is `auto` (default), `sibling` or `zed`, with an optional `worktree.dir`. `auto` uses Zed's location when the project's `.zed/settings.json` sets `git.worktree_directory`, else the sibling `../<repo>-<slug>`.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: Rexomp places new worktrees where the Zed editor does: `<parent of the main worktree>/worktrees/<project>/<branch>/<project>`, keeping the slashes of the branch name (for example `~/code/worktrees/my-app/feat/login/my-app`). Worktrees made by Zed and by Rexomp therefore live side by side.
