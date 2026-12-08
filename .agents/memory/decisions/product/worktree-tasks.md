# Worktree tasks

Decided for rexomp 1.0: the Work pane's Tasks section lists the project's tasks and runs one in a pane of the rexompTab's Rex tab: the `zed` plugin's tasks from `.zed/tasks.json` (except `create_worktree` ones; `worktree.tasks.zed_tasks` points elsewhere) and `[[worktree.tasks.list]]`, whose entries take only `label`, `command`, `args` and `cwd`. `worktree.tasks.pinned` tasks also appear as buttons with number keys.

Each task line shows the state of its last run in this rexompTab, read from its `terms/` dir: `running` (yellow), `done` (green) or `exit <code>` (red); nothing when it never ran. While it runs, the line ends with two clickable icons (the panel's `row_icons`): Restart (`s`) and Kill (`k`), which run `rexomp pane restart|stop <term dir>`; the keys act on the selected row. Icons in the line were chosen over buttons under the panel so no empty band is kept when no task runs.

Tasks that ran (running, done or failed) come first, the never-run ones after, each group in its own order. The heading shows `Tasks` and a compact `/ search` button that starts the filter as the `/` key does. While the filter is typed or not empty, the button is replaced by a fixed-width input field in the same style that shows the text (the end of it when it overflows), with a cursor while typing; clicking the field or pressing `/` resumes typing with the kept text, and Esc clears the filter and brings the button back. The filter is a case-insensitive substring match and never hides a task that ran (`keep = "state != null"`). The section shows at most 10 tasks (`height = { max = 10 }`, more when more tasks ran); the others hide behind `… N more` and the keyboard selection scrolls to them, as in the other dashboard lists.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: the `Work` pane of a worktree tab lists the project's tasks and runs them in a pane of that tab. Tasks use the Zed task format (`label`, `command`, `args`, `cwd`, `env`, `allow_concurrent_runs`, `reveal`, `hide`); they can be imported from a project's `.zed/tasks.json` with `[worktree.tasks] zed_tasks`, and defined or overridden in the config under `[[worktree.tasks.list]]`. `pinned` tasks also appear as buttons with number keys. A task already running is focused instead of being started twice, unless it allows concurrent runs.
