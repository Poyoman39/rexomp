# When agents use subagents

Decided: once the user defines a subagent ([`mixed-subagents.md`](mixed-subagents.md)), agents use it by themselves, under a strong rule in their prompt. `subagents.use` sets the rule: `prefer` (default), `only`, `ask`, `native` (1.63.0) or `off`.

- **`prefer`**: "When a piece of the work fits one of these descriptions, you MUST hand it to that subagent, however small it is." Keep this sentence as it is: in the study, all four harnesses followed it, 8 times out of 8, on a one-line fix. Native subagents stay available.
- **`only`** has the same rule and also refuses the harness's native subagents, with a message that names the user's own.
- **`ask`**: only when the user asks for one.
- **`native`** (1.63.0): the agent delegates with its harness's own subagents, and starts one of the user's only when the user, or a skill or instruction it is running, names it. Why not `ask`: `ask` says nothing about native subagents and wants the user's own request, so a review skill that names the user's reviewers would be blocked.

**Per role** (1.63.0): `subagents.use_by_role.<role>` sets the rule of one role, with the fallback of [`agent-per-role.md`](agent-per-role.md): `child_tab`, `rexomp_tab`, `subagents.use`. Why: a top-level tab on one harness can delegate to the user's subagents while its children, on another, use their native ones.

**`explicit = true`** on a subagent (1.63.0): never on an agent's own initiative, whatever the rule, only when it is named. Why: reviewers must stay callable by name from every role, but under `prefer` an agent must start them as soon as a description fits. The strong sentence never covers them. If every subagent a role sees is explicit, `only` refuses no native one, since nothing would replace it.

**Not frozen** (1.63.0): the rule and the definitions are read at each start, unlike the model and effort. They are part of the prompt, which is rebuilt at each start anyway, and they say how to work, not which session this is. So a respawn applies a correction.

Why `prefer` and not `only` by default: refusing native subagents breaks what relies on them, such as a review skill that starts parallel reviewers, Claude Code skills that fork, and agy's `/swarm`. The rule alone was enough to make agents delegate.
