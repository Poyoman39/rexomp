---
description: Change the rexomp dashboard or Work pane in plain words (an agent edits its definition)
argument-hint: [request]
---
Open the rexomp dashboard agent for this request (may be empty):

<request>
$ARGUMENTS
</request>

Make exactly one bash call and nothing else: no reading, no research, no rewriting of the text beyond an attached image (below). Never edit the dashboard yourself; the dashboard agent does it.

Images: the new agent gets only this text, none of the user's attachments. Write the absolute path of each attached image in the place of its token (such as `[Image #1]`), or at the end of the text when it has none. Your conversation gives the path beside the image: `path=` in its tag, `[Image: source: <path>]`, or the list of uploaded images. If the command refuses an image, correct its path and run it again.

With an empty request, run `rexomp dashboard edit`. Otherwise pass the text verbatim through a quoted heredoc so no character is interpreted. Its delimiter must not appear anywhere in the text: use `REXOMP_DASHBOARD`, or if the text contains it, `REXOMP_DASHBOARD_` followed by random letters.

```
rexomp dashboard edit --stdin <<'REXOMP_DASHBOARD'
<text verbatim>
REXOMP_DASHBOARD
```

Then tell the user in one line that the dashboard agent runs in the new tab.
