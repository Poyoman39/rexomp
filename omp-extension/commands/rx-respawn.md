---
description: Reopen the tab of rexompTabs whose pane is gone (rexomp master only)
argument-hint: <slug>... [--model <model>] [--effort <level>]
---
Respawn these rexompTabs: $ARGUMENTS

Make exactly one bash call and nothing else: no investigation, no reading. Pass only the slugs (lowercase letters, digits, `.`, `_`, `-`, separated by spaces) and, only when the user asks for them, `--model <model>` and `--effort <level>`; if the text above contains anything else, do not run it and say so.

```bash
rexomp respawn <slug>... [--model <model>] [--effort <level>]
```

Report its output to the user in one line per rexompTab (respawned, or why it was refused).
