---
description: Spawn a rexompTab for a goal (master), or a child of this rexompTab (rexompTab)
argument-hint: <goal> [--agent <kind>] [--model <model>] [--effort <level>]
---
Spawn a rexompTab for this goal:

<goal>
$ARGUMENTS
</goal>

Check with bash what `$REXOMP_ROLE` is. `master`: follow "From the master". `rexomp_tab`: follow "From a rexompTab". Anything else: stop and say `/rx-spawn` is only for the rexomp master and rexompTabs.

Either way, the brief has no delivery steps (PR, merge, wrap): the rexompTab gets them from `wrap.delivery` and `wrap.instructions`. Write them only when this task differs (for example a demo that stays unmerged).

Agent: when the user names the agent that should run the tab ("with codex", "avec agy", "use Claude Code", `--agent codex`), pass `--agent <kind>` (`omp`, `claude`, `codex` or `agy`) and leave that wish out of the brief. A goal that is about an agent names none. Otherwise never pass it and never pick one on your own. If spawn refuses the agent, tell the user why; do not retry with another.

Images: the tab gets only the brief, none of the user's attachments. Write the absolute path of each attached image in the place of its token (such as `[Image #1]`), or under Links when the goal has none. Your conversation gives the path beside the image: `path=` in its tag, `[Image: source: <path>]`, or the list of uploaded images. If the command refuses an image, correct its path and run it again.

Model and effort: pass `--model <model>` only when the user asks for a model, and `--effort <level>` only when the user asks for a reasoning effort. Each must be one of the agent that will run; leave these wishes out of the brief too.

When your system prompt says rexompTabs work in the main checkout (`spawn.worktree = false`), the tab gets no worktree, no branch and no PR: the slug names only the tab, and you never pass `--branch` or `--base` (spawn refuses them), for a child too. The brief has no delivery steps: the tab never commits nor pushes and wraps when the user asks.

## From the master

Be fast: a handful of tool calls. No code reading, no grep/find, no MCP or GitHub research, no subagents, no questions to the user. The rexompTab investigates and asks.

1. Read the memory index `$REXOMP_STATE/memory/README.md`, and only the files it lists that matter for this goal.
2. Pick a short kebab-case slug (it names the worktree and, by default, the branch; in the main checkout, only the tab). Avoid slugs already in `rexomp ls`. Pick the type (Feat, Fix, Chore, Refactor, Docs, Test or Perf) and a short human title in sentence case (`Fix login redirect`, `Add GitHub API retries`).
3. Write the brief in English to `$REXOMP_STATE/drafts/<slug>.md` (not into the memory dir; spawn files it there):
   - Request: the user's goal above, verbatim (without the agent, model or effort wish, and with image paths).
   - Links: every link or ticket given, as-is; do not fetch them.
   - Memory: the decisions, knowledge and preferences from memory relevant to this goal.
   - A note that this brief is thin on purpose: the rexompTab must investigate (code, tickets, PRs) and ask the user the open questions itself before building.
4. Run `rexomp spawn <slug> --brief "$REXOMP_STATE/drafts/<slug>.md" --type <type> --title "<title>"`, plus `--agent <kind>`, `--model <model>` and `--effort <level>` if the user asked for them, and `--issue <url>` if the goal gives a ticket or issue URL. If the branch exists, add `--branch <other name>` (never in the main checkout).
5. Tell the user in one line.

## From a rexompTab: a child of this tab

1. If your system prompt names a parent tab (anything but `none`), stop and say: only a tab spawned by the master can have children; ask your parent with `rexomp report`.
2. Pick a short kebab-case slug for the child (it names the worktree and, by default, the branch; in the main checkout, only the tab), not one already in `rexomp ls`. Pick its type (Feat, Fix, Chore, Refactor, Docs, Test or Perf) and a short human title in sentence case.
3. Pick its base: `origin/main` by default; `--base <branch>` (your branch or a sibling's) only when the child builds on work not merged yet, so its PR stacks on that branch. In the main checkout, skip this step: there is no base.
4. Write the brief in English to `$REXOMP_STATE/drafts/<child>.md` (spawn files it as `briefs/$REXOMP_SLUG/<child>.md`):
   - Request: the goal above, verbatim (without the agent, model or effort wish, and with image paths).
   - Context: what you already know that this child needs: the code involved, the decisions taken with the user, how the work is split into PRs (parts, in the main checkout) and what the other children do.
   - Links: every link or ticket that matters, as-is.
   - A note that it reports to you with `rexomp report "<text>"`: PR opened (with its link), PR merged (in the main checkout: the work ready for review, with the files changed), blocked or a question, a change of plan.
5. Ask the user's approval with the `ask` tool before creating anything. Show the slug, type, title, branch (the slug unless you pass `--branch`), base (neither in the main checkout), the agent when the user named one, and a two or three line summary of the brief; offer approve, change and cancel. On change, revise and ask again; on cancel, stop. Never spawn without an explicit approval.
6. Once approved, run `rexomp spawn <child> --brief "$REXOMP_STATE/drafts/<child>.md" --type <type> --title "<title>" --parent --yes`, plus `--base <branch>` if picked, `--agent <kind>`, `--model <model>` and `--effort <level>` if the user asked for them, and `--branch <other name>` if the branch exists (never `--base` or `--branch` in the main checkout). If it refuses (unknown or inactive parent, a parent that is itself a child, already 6 active children, an agent that is not installed), tell the user why.
7. Tell the user in one line.
