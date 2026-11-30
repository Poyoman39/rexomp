# Worktree init

Decided: Rexomp reuses the worktree init that a project already describes for the Zed editor. When it creates a worktree, it runs the tasks of `<main worktree>/.zed/tasks.json` that have the `create_worktree` hook, in order, with `ZED_MAIN_GIT_WORKTREE` and `ZED_WORKTREE_ROOT` set as Zed does. They run in an `Init` pane on the right of the new tab, without focus and without blocking the tab's agent; the pane closes when they all succeed and stays open on a failure. A Rexomp-specific init setting may come later, if a project without Zed needs one.
