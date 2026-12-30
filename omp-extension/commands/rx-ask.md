---
description: Open an agent in its own tab that answers a question or does something without changing code (rexomp master only)
argument-hint: <question or request> [--agent <kind>] [--model <model>]
---
Open a rexomp ask tab for this:

<question>
$ARGUMENTS
</question>

Make exactly one bash call and nothing else: no reading, no research, no rewriting of the text beyond an agent or model wish and an attached image (both below). If `$REXOMP_ROLE` is not `master`, `rexomp ask` refuses; just report it. If the question is empty, make no call: ask the user what to ask, then open the tab with their answer.

Agent: when the user names the agent that should answer ("with codex", "avec agy", "use Claude Code", `--agent codex`), add `--agent <kind>` (`omp`, `claude`, `codex` or `agy`) after `rexomp ask` and remove that wish from the text. A question about an agent names none. Otherwise never pass it and never pick one on your own. If the agent is refused, tell the user why; do not retry with another.

Model: add `--model <model>` only when the user asks for a model, which must be one of the agent that will run, and remove that wish from the text too.

Images: the new agent gets only this text, none of the user's attachments. Write the absolute path of each attached image in the place of its token (such as `[Image #1]`), or at the end of the text when it has none. Your conversation gives the path beside the image: `path=` in its tag, `[Image: source: <path>]`, or the list of uploaded images. If the command refuses an image, correct its path and run it again.

Pass the rest of the text verbatim through a quoted heredoc so no character is interpreted. Its delimiter must not appear anywhere in the text: use `REXOMP_ASK`, or if the text contains it, `REXOMP_ASK_` followed by random letters.

```
rexomp ask [--agent <kind>] [--model <model>] <<'REXOMP_ASK'
<text verbatim>
REXOMP_ASK
```

Then tell the user in one line that it runs in the new tab.
