# Child rexompTabs

Decided: `/rx-spawn <goal>` run inside a rexompTab creates a child of that tab. The agent writes the brief, asks the user's approval with omp's `ask` tool (title, branch, base, brief summary), then runs `rexomp spawn <slug> --brief <file> --parent --yes …` (parent = `$REXOMP_SLUG`). The CLI requires `--yes` with `--parent`; it cannot verify the consent, so approval is a prompt rule.

Decided: a child branches from `origin/main` by default; `--base <branch>` (the parent's or a sibling's branch) stacks it, recorded as the child's `base`.

Decided (1.63.0): a child has its own agent, model, effort and subagent settings, `child_tab`, which fall back to those of `rexomp_tab` ([`agent-per-role.md`](agent-per-role.md)).

Decided: one level only. A child cannot spawn ("only a tab spawned by the master can have children; ask your parent with rexomp report"). A parent has at most 6 active children and must be active.

Decided: a child's wrap ping and its `rexomp report "<text>"` (PR opened or merged, blocked, question, plan change) go to its parent's inbox, never to the master. The parent uses `rexomp tell <child> "<text>"`, without approval; only the child's parent may. Each tab's inbox uses the master inbox protocol (new, claimed, held, done) and delivers like a master ping.

Decided: the master sees children (`rexomp ls`, dashboard rows indented under their parent) but gets nothing from them. Only the parent's wrap pings the master, and its summary must cite every child slug.

Decided: a parent's wrap cascades. Every check runs first on the parent and all its active children; one refusal lists every problem and changes nothing. A child with a summary wraps with its own result; one without wraps `cancelled` with a generated summary. Then the parent wraps.

Decided: children's briefs and summaries are `briefs/<parent>/<child>.md` and `summaries/<parent>/<child>.md`, left out of the memory index. The parent may write its children's briefs.

Decided: the parent's Work pane has a children panel (title, branch, PR, status, last report, digit jumps); a child's tab is `↳ [Type] Title`, right after its parent's tab.

Decided: reports to a closed parent wait in its inbox until `/rx-respawn`; `rexomp wrap --slug <child>` still pings the parent; a respawned child keeps its parent; tabs without a parent are unchanged; pruning a wrapped parent removes its wrapped children.

Why: one big request split into several PRs was handled by a single tab, and the user lost track of which PR held what.
