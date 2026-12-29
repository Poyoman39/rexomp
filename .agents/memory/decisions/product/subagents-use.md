# When agents use subagents

Decided: once the user defines a subagent ([`mixed-subagents.md`](mixed-subagents.md)), agents use it by themselves, under a strong rule in their prompt. `subagents.use` sets the rule: `prefer` (default), `only`, `ask` or `off`.

- **`prefer`**: "When a piece of the work fits one of these descriptions, you MUST hand it to that subagent, however small it is." Keep this sentence as it is: in the study, all four harnesses followed it, 8 times out of 8, on a one-line fix. Native subagents stay available.
- **`only`** has the same rule and also refuses the harness's native subagents, with a message that names the user's own.
- **`ask`**: only when the user asks for one.

Why `prefer` and not `only` by default: refusing native subagents breaks what relies on them, such as a review skill that starts parallel reviewers, Claude Code skills that fork, and agy's `/swarm`. The rule alone was enough to make agents delegate.
