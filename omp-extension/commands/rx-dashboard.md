---
description: Change the rexomp dashboard or Work pane in plain words (an agent edits its definition)
argument-hint: [request]
---
Open the rexomp dashboard agent for this request (may be empty):

<request>
$ARGUMENTS
</request>

Make exactly one bash call and nothing else: no reading, no research, no rewriting of the text. Never edit the dashboard yourself; the dashboard agent does it.

With an empty request, run `rexomp-next dashboard edit`. Otherwise pass the text verbatim through a quoted heredoc so no character is interpreted. Its delimiter must not appear anywhere in the text: use `REXOMP_DASHBOARD`, or if the text contains it, `REXOMP_DASHBOARD_` followed by random letters.

```
rexomp-next dashboard edit --stdin <<'REXOMP_DASHBOARD'
<text verbatim>
REXOMP_DASHBOARD
```

Then tell the user in one line that the dashboard agent runs in the new pane.
