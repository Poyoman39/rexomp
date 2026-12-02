---
description: Restart a rexompTab's init (stops it first if it hangs)
argument-hint: [slug]
---
Restart the init of a rexompTab. Slug given (may be empty): $ARGUMENTS

Make exactly one bash call and nothing else: no investigation, no reading. Pass only the slug (lowercase letters, digits, `.`, `_`, `-`), or nothing; if the text above is anything else, do not run it and say so.

```bash
rexomp reinit [<slug>]
```

From a rexompTab, an empty slug means this rexompTab; from the master a slug is required (`rexomp reinit` says so). Report its output to the user in one line.
