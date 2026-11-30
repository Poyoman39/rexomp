---
description: Start a task in a new Rexomp worktree tab
argument-hint: "<task, ticket link or branch>"
---
Start this work in a new Rexomp worktree: $ARGUMENTS

1. Work out the task. It is free text, a Notion ticket link or id the user mentions, or a branch name.
2. Propose a branch name `<type>/<id>-<slug>`:
   - `type`: `fix`, `feat`, `chore`, `docs`, `refactor` or `test`, from the task;
   - `id`: the ticket id, only when one is known; otherwise use `<type>/<slug>`;
   - `slug`: 3 to 6 words, kebab-case, lowercase ASCII;
   - 50 characters at most in total.
3. Check that the name is free: `git branch --list <name>` and `git ls-remote --heads origin <name>` must print nothing. If it is taken, propose another one.
4. Ask the user to confirm or edit the branch name, with the `ask` tool if you have it. Never create the worktree without that confirmation.
5. Run `{{rexomp}} worktree new <branch> --task "<the task in one or two sentences>"`, adding `--ticket <url>` when the user gave a ticket link or you found one. If the ticket has a start workflow, it creates nothing: it prints the Notion change it would make and exits 1 with "Not written". Ask the user about exactly that change, and rerun the same command with `--yes` only after an explicit yes. Report the path it prints.
