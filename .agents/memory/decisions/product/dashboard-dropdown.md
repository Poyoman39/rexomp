# Dashboard dropdown button for Zed tasks

Decided: a dashboard button can be a dropdown: `action = "dropdown"` with `source = "<source id>"`, declared like other buttons (`key`, `label`, `kind`), e.g. `{ key = "t", label = "Tasks", kind = "task", action = "dropdown", source = "plugin:zed/tasks" }`. The source uses the usual id scheme (Johan chose `plugin:zed/tasks` over a dedicated `zed-tasks` key) so it reads as a plugin source; only `plugin:zed/tasks` is accepted for now.

- The box opens under the button: a header (the label, and the source `zed · .zed/tasks.json`), a `›` filter with the match count, the rows (gear icon, matched part bold, selected row marked `▶`), and footer hints `↑↓ move · Enter run · Esc close`.
- Mouse, per the dashboard mouse rules: a click on the button opens it, a click on a row runs it, a click outside closes it.
- Zed has no CLI to run one of its tasks (checked `zed --help` and zed.dev/docs/reference/cli on 2026-12-03), so rexomp runs the task itself in a service pane: the zed plugin gives each task a `run` shell line that exports `ZED_WORKTREE_ROOT` and `ZED_MAIN_GIT_WORKTREE` (the project root in the master view) and applies the task's `cwd`, `env` and `args`.
- Not in any built-in template (simple by default).
