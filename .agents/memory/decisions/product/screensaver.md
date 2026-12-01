# Screensaver

Decided for rexomp 1.0: the same screensaver runs in the dashboard and the Work pane. It is `[ui.screensaver] enabled` (default `true`) and `idle_minutes` (1 to 1440, default 10); 0.x's top-level `[screensaver]` is ignored with a note.

In a Rex tab with several idle rexomp panes, only the largest plays the scene, the others stay untouched, and input in any pane wakes them all. Decided 2026-12 after a demo of three variants: leader only, linked panes, split roles.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: Rexomp's own panes (the preview and the work summary) show a screensaver after a period without any key or mouse input: Pistache walks over the pane and eats its text, visually only; any input brings the screen back untouched. The delay is `[screensaver] idle_minutes` in the config, 10 minutes by default, and `0` turns it off. The animation mixes two ideas: the pane slowly dims, Pistache eats the letters, which fall and pile up at the bottom, then it falls asleep on the pile and wakes now and then to nibble a letter.
