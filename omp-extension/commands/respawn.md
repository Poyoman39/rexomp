---
description: Reopen the tab of rexomp workers whose pane is gone (rexomp master only)
argument-hint: <slug>... [--model <model>]
---
Respawn these rexomp workers: $ARGUMENTS

Make exactly one bash call and nothing else: no investigation, no reading. Pass only the slugs (lowercase letters, digits, `.`, `_`, `-`, separated by spaces) and an optional `--model <model>`; if the text above contains anything else, do not run it and say so.

```bash
rexomp-next respawn <slug>... [--model <model>]
```

Report its output to the user in one line per worker (respawned, or why it was refused).
