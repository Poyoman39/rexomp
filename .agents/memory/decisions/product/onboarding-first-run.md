# Onboarding on first run

Decided: the first launch (no `seen` in `$XDG_CONFIG_HOME/rexomp/setup.toml`) opens the master directly on defaults (built-in dashboard, no templates installed), shows one display-only notice offering `rexomp onboard --pane`, and records `seen` as the current version (`docs/architecture.md` §19). Onboarding is never in the launch path; `rexomp onboard [--pane]` runs the TUI below. Why: simple by default, depth on demand: a calm first screen, depth opt-in.

The steps are `settings` (scalar config keys, after detection), `templates` (built-in dashboard templates with a live preview) and `theme` (`ui.color_theme` and `ui.button_style` (two-tone, left-bar or outline), two radio lists; moving the cursor only moves the marker, Space/Enter/click selects and applies live over a dashboard preview; saved with the Save and finish button, restored on `q` or `s`). `s` skips everything; `q` or Esc stops for later, keeps the finished steps, and the next `rexomp onboard` resumes at the first unfinished one.

The `settings` step shows the selected key's schema description (and an Enum's values) as a dim line under the list; Zed's user `tasks.json` under `$XDG_CONFIG_HOME/zed/` is suggested for `worktree.tasks.zed_tasks`.

The `settings` step has a button `i` that opens the setup agent (the one `rexomp setup` opens) stacked with the master, in one pane. Its label is computed from the current year: `Heeey, it's <year>, forms are so <year - 1>: Configure with an Agent`, or `It's <year>, forms are so <year - 1>: Configure with an Agent` when the long one does not fit the width, else `Configure with an Agent`, on its own row under the other buttons so it is always shown.

`rexomp onboard --step settings|templates|theme` (forwarded by `--pane`) opens on that step even when it is done; the dashboard's Settings button uses it.

Right or Tab continues to the next step (as Enter on Continue does), except on the last step, where they do nothing: only Enter or the button finish. Left or Shift-Tab shows the previous step again. Clicking a step name in the breadcrumb shows that step (no save, no apply); the current step and hidden steps are not clickable. Leaving the templates step applies the picked templates in the background: the next step shows at once, the footer shows a Pistache spinner while the dashboard sources are checked, and the result lands in the status line. `templates` counts as done only if the apply succeeds. Finishing or quitting while it runs waits for it, spinner visible. The Continue button sits at the bottom right of every step and reads `Save and finish` on the last one. Every list row is clickable and does what Space does on it; hovering never changes a value.

The onboarding screen opens with a title in a big half-block font that depends on the mode: `WELCOME` then `rexomp {current} · first-time setup` on first run, `WHAT'S NEW` then `rexomp {seen} → {current}` after an upgrade, and `ONBOARDING` then `rexomp {current} · review your settings and templates` when run again on the same version; the big word falls back to the normal-size line when it does not fit the width.

Superseded: the first launch used to run the onboarding TUI in the master pane before the dashboard opened, the only prompt in the launch path. It changed because a forced setup made the first screen heavy; defaults are enough to start.
