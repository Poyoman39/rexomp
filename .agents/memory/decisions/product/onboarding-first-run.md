# Onboarding on first run

Decided: in rexomp 1.0, the first launch (no `seen` in `$XDG_CONFIG_HOME/rexomp/setup.toml`) runs an onboarding TUI in the master pane before the dashboard opens (`docs/architecture.md` §19). It is the only prompt in the launch path: the "no prompt in the launch path" principle still holds for every later launch.

The steps are `settings` (scalar config keys, after detection), `templates` (built-in dashboard templates with a live preview) and `theme` (`ui.color_theme` and `ui.panel_colors`, applied live over a dashboard preview, saved on Enter or Continue, restored on `q` or `s`). `s` skips everything; `q` or Esc stops for later, keeps the finished steps, and the next launch resumes at the first unfinished one.

The `settings` step shows the selected key's schema description (and an Enum's values) as a dim line under the list; Zed's user `tasks.json` under `$XDG_CONFIG_HOME/zed/` is suggested for `worktree.tasks.zed_tasks`.

Right or Tab continues to the next step (as Enter on Continue does), Left or Shift-Tab shows the previous step again; Continue is a clickable button.

The onboarding screen opens with a title in a big half-block font that depends on the mode: `WELCOME` then `rexomp {current} · first-time setup` on first run, `WHAT'S NEW` then `rexomp {seen} → {current}` after an upgrade, and `ONBOARDING` then `rexomp {current} · review your settings and templates` when run again on the same version; the big word falls back to the normal-size line when it does not fit the width.
