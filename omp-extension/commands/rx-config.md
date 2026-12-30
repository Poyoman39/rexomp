---
description: Configure rexomp (name, language, models, this project's init and deploy scripts) with a setup agent
argument-hint: [request]
---
Open a rexomp setup pane for this request (may be empty):

<request>
$ARGUMENTS
</request>

Make exactly one bash call and nothing else: no reading, no research, no rewriting of the text beyond an attached image (below). Never edit rexomp's config or scripts yourself; the setup agent does it.

Images: the new agent gets only this text, none of the user's attachments. Write the absolute path of each attached image in the place of its token (such as `[Image #1]`), or at the end of the text when it has none. Your conversation gives the path beside the image: `path=` in its tag, `[Image: source: <path>]`, or the list of uploaded images. If the command refuses an image, correct its path and run it again.

With an empty request, run `rexomp setup`. Otherwise pass the text verbatim through a quoted heredoc so no character is interpreted. Its delimiter must not appear anywhere in the text: use `REXOMP_SETUP`, or if the text contains it, `REXOMP_SETUP_` followed by random letters.

```
rexomp setup --stdin <<'REXOMP_SETUP'
<text verbatim>
REXOMP_SETUP
```

Then tell the user in one line that setup runs in the new pane.
