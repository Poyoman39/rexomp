# Worktree tasks

Decided for rexomp 1.0: the Work pane's Tasks section lists the project's tasks and runs one in a pane of the rexompTab's Rex tab: the `zed` plugin's tasks from `.zed/tasks.json` (except `create_worktree` ones; `worktree.tasks.zed_tasks` points elsewhere) and `[[worktree.tasks.list]]`, whose entries take only `label`, `command`, `args` and `cwd`. `worktree.tasks.pinned` tasks also appear as buttons with number keys.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: the `Work` pane of a worktree tab lists the project's tasks and runs them in a pane of that tab. Tasks use the Zed task format (`label`, `command`, `args`, `cwd`, `env`, `allow_concurrent_runs`, `reveal`, `hide`); they can be imported from a project's `.zed/tasks.json` with `[worktree.tasks] zed_tasks`, and defined or overridden in the config under `[[worktree.tasks.list]]`. `pinned` tasks also appear as buttons with number keys. A task already running is focused instead of being started twice, unless it allows concurrent runs.
