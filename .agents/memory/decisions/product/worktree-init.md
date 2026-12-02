# Worktree init

Decided for rexomp 1.0: a new worktree's init is the project's `init.sh`: the user's `~/.config/rexomp/projects/<project>/init.sh` when it exists, else the repo's `.rexomp/init.sh` once the user trusts it ([`repo-script-trust.md`](../tech/repo-script-trust.md)), run in an init pane beside the rexompTab; without one, the `zed` plugin runs the project's `.zed/tasks.json` tasks that have the `create_worktree` hook. `[worktree.init]` is ignored with a note.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: Rexomp can reuse the worktree init that a project already describes for the Zed editor, when the user's config enables it with `[worktree.init] zed_tasks = ".zed/tasks.json"` (a path relative to the main worktree); without it, no init runs. When it creates a worktree, it runs the tasks of the configured file that have the `create_worktree` hook, in order, with `ZED_MAIN_GIT_WORKTREE` and `ZED_WORKTREE_ROOT` set as Zed does. They run in an `Init` pane on the right of the new tab, without focus and without blocking the tab's agent; the pane closes when they all succeed and stays open on a failure. Other init sources can be added later next to `zed_tasks`.
