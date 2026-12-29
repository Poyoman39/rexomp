# Wrap always reaches the master or the parent

Decided: once every safety check passed (result, summary, PR, clean status, nothing unpushed, `pre_wrap` hooks), the wrap stores its result, closes the child panes and commits right away: the worktree is still there, but the checks proved it holds no work to lose. Every later step is best effort, recorded, and retried by `rexomp wrap --slug S`, in this order: registry, done log, ping, worktree, leftovers, branch, cleanup, `post_wrap` hooks, sync-main. The ping goes to the master, or, for a child rexompTab, to its parent's inbox ([`child-tabs.md`](child-tabs.md)). The ping never waits for filesystem cleanup. The worktree step renames the worktree to `<parent>/.rexomp-trash/<slug>-<millis>`, runs `git worktree prune`, and deletes the trash dir in a detached `rm -rf`; never `git worktree remove --force`. A worktree path without `<wt>/.git` counts as gone.

A tab with a running subagent of the user's own is refused among those checks, since the wrap would stop it ([`subagents-stop-with-caller.md`](subagents-stop-with-caller.md)).

Why: a `git worktree remove` that outlived its 60 s deadline on a huge ignored `node_modules` left a half-removed worktree that made every later wrap fail, so the master was never pinged.
