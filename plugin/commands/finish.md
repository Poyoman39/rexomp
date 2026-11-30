---
description: Finish this worktree's Notion ticket - fill the required fields, then apply the workflow
argument-hint: "[notes]"
---
Finish the Notion ticket of this worktree. Extra notes from the user: $ARGUMENTS

Every Notion write needs the user's explicit yes first: ask with the `ask` tool, showing exactly what will be written, and pass `--yes` only after that yes. Without `--yes` the command refuses and exits 1.

1. Run `{{rexomp}} ticket show`. It prints the ticket's properties and its `finish` workflow: the `require`d properties, which of them are `empty`, the allowed `options` of select and multi-select properties, the `guide` to follow, `set_by` (which outcome each value leads to) and `comment_unless`.
2. For each empty required property, draft a value from what was done in this worktree (commits, diff, PR, the conversation), following the `guide`. Select and multi-select values must use existing option names, byte for byte.
3. Show the drafts and ask the user to confirm or edit each one. Never write a value the user has not confirmed.
4. Write each confirmed value with `{{rexomp}} ticket set "<property>" '<Notion API property value as JSON>' --yes`, for example `'{"select":{"name":"<option>"}}'`, `'{"multi_select":[{"name":"<option>"}]}'` or `'{"rich_text":[{"text":{"content":"<text>"}}]}'`.
5. Run `{{rexomp}} ticket finish`. It refuses while a required property is still empty; otherwise it prints the change it would make (for example `Set Lifecycle to ⏳ Fixed next deploy on "…"?`) and exits 1 with "Not written". Ask the user about exactly that change, then run `{{rexomp}} ticket finish --yes`.
6. If the resulting lifecycle is not in `comment_unless`, draft an English comment for the ticket, ask the user to confirm or edit it, then post it with `{{rexomp}} ticket comment "<text>" --yes`.
7. Run `{{rexomp}} report "<branch>: finished, RCA filled"`.

A Notion error about a capability means the integration needs "Update content" (or "Insert comments" for comments) at https://www.notion.so/profile/integrations: tell the user.
