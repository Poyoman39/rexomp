---
description: Restart a rexomp worker's init (stops it first if it hangs)
argument-hint: [slug]
---
Restart the init of a rexomp worker. Slug given (may be empty): $ARGUMENTS

Make exactly one bash call and nothing else: no investigation, no reading. Pass only the slug (lowercase letters, digits, `.`, `_`, `-`), or nothing; if the text above is anything else, do not run it and say so.

```bash
rexomp-next reinit [<slug>]
```

From a worker, an empty slug means this worker; from the master a slug is required (`rexomp-next reinit` says so). Report its output to the user in one line.
