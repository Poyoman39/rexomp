---
description: Spawn a rexomp worker for a goal (rexomp master only)
argument-hint: <goal> [--model <model>]
---
Spawn a rexomp worker for this goal:

<goal>
$ARGUMENTS
</goal>

Be fast: a handful of tool calls. No code reading, no grep/find, no MCP or GitHub research, no subagents, no questions to the user. The worker investigates and asks.

1. Check with bash that `$REXOMP_ROLE` is `master`. If not, stop and say `/rx-spawn` is only for the rexomp master.
2. Read the memory index `$REXOMP_STATE/memory/README.md`, and only the files it lists that matter for this goal.
3. Pick a short kebab-case slug (it names the worktree and, by default, the branch). Avoid slugs already in `rexomp-next ls`. Pick the type (Feat, Fix, Chore, Refactor, Docs, Test or Perf) and a short human title in sentence case (`Fix login redirect`, `Add GitHub API retries`).
4. Write the brief in English to `$REXOMP_STATE/drafts/<slug>.md` (not into the memory dir; spawn files it there):
   - Request: the user's goal above, verbatim (without a trailing `--model <model>`).
   - Links: every link or ticket given, as-is; do not fetch them.
   - Memory: the decisions, knowledge and preferences from memory relevant to this goal.
   - A note that this brief is thin on purpose: the worker must investigate (code, tickets, PRs) and ask the user the open questions itself before building.
5. Run `rexomp-next spawn <slug> --brief "$REXOMP_STATE/drafts/<slug>.md" --type <type> --title "<title>"`, plus `--model <model>` if the goal ends with `--model <model>`. If the branch exists, add `--branch <other name>`.
6. Tell the user in one line.
