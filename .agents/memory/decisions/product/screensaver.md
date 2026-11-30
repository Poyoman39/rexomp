# Screensaver

Decided: Rexomp's own panes (the preview and the work summary) show a screensaver after a period without any key or mouse input: Pistache walks over the pane and eats its text, visually only; any input brings the screen back untouched. The delay is `[screensaver] idle_minutes` in the config, 10 minutes by default, and `0` turns it off. The animation mixes two ideas: the pane slowly dims, Pistache eats the letters, which fall and pile up at the bottom, then it falls asleep on the pile and wakes now and then to nibble a letter.
