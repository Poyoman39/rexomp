# Screensaver

Decided for rexomp 1.0: the same screensaver runs in the dashboard and the Work pane. It is `[ui.screensaver] enabled` (default `true`) and `idle_minutes` (1 to 1440, default 10); 0.x's top-level `[screensaver]` is ignored with a note.

In a Rex tab, every idle rexomp pane plays the same scene and draws its own part of it, as one world seen through the panes; input in any pane wakes them all. Decided 2026-12-03 after a demo; it supersedes the leader-only choice of 2026-12-01, where only the largest pane played and the others stayed untouched.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: Rexomp's own panes (the preview and the work summary) show a screensaver after a period without any key or mouse input: Pistache walks over the pane and eats its text, visually only; any input brings the screen back untouched. The delay is `[screensaver] idle_minutes` in the config, 10 minutes by default, and `0` turns it off. The animation mixes two ideas: the pane slowly dims, Pistache eats the letters, which fall and pile up at the bottom, then it falls asleep on the pile and wakes now and then to nibble a letter.
