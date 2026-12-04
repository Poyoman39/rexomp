---
description: Open an agent in its own tab that answers a question or does something without changing code (rexomp master only)
argument-hint: <question or request> [--model <model>]
---
Open a rexomp ask tab for this:

<question>
$ARGUMENTS
</question>

Make exactly one bash call and nothing else: no reading, no research, no rewriting of the text. If `$REXOMP_ROLE` is not `master`, `rexomp ask` refuses; just report it. If the question is empty, make no call: ask the user what to ask, then open the tab with their answer.

The agent uses omp's `rexomp-ask` model role (or omp's default model if that role is not set). If the text ends with `--model <model>`, remove that from the text and add `--model <model>` after `rexomp ask`. Pass the text verbatim through a quoted heredoc so no character is interpreted. Its delimiter must not appear anywhere in the text: use `REXOMP_ASK`, or if the text contains it, `REXOMP_ASK_` followed by random letters.

```
rexomp ask [--model <model>] <<'REXOMP_ASK'
<text verbatim>
REXOMP_ASK
```

Then tell the user in one line that it runs in the new tab.
