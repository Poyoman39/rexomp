# Mixed subagents

Decided (1.61.0): an agent of any harness (omp, Claude Code, Codex, agy) can hand work to a subagent of any harness and model, defined by the user in `[subagents.<name>]` with a `description`, an `agent` and optionally a `model` and an `effort`. It starts one with `rexomp sub <name> "<task>"`. In the code and the state such a subagent is a *sub*; the subagents a harness runs itself are *native*.

- Why: the best agent to talk to is not always the best one to write code. A tab can run on a fast agent and leave the code to a stronger model.
- **Opt-in.** Without an enabled definition, or with the policy `off`, nothing changes: the same prompts byte for byte, the same hooks, tools and panes, no new inbox, panel, process or message. The reason is that most users run one harness and must not pay, in tokens or in noise, for a feature they do not use.
- **The definition chooses the harness and the model**, not the calling agent: it only picks a name from the descriptions. So [`agent-per-role.md`](agent-per-role.md)'s "agents never choose" still holds.
- **Visibility per role** (1.63.0): `roles` lists who sees a definition and may start it; absent, every role. It is exact, without the fallback of the other per-role settings: `rexomp_tab` excludes children, which are `child_tab`. A fallback would leave no way to hide one from children only. An empty list is an error, since `enabled = false` already says it.
- **`rexomp sub <name>` enforces it** (1.63.0), not only the prompt: an agent can find a name elsewhere, for example in a brief. The caller's role comes from the records, not from its environment alone. `off` refuses too; `native` and `explicit` never do, since the CLI cannot know who named the subagent. A plain shell pane is the user's and may start every enabled one, unless `subagents.use` is `off`. Subs that already exist stay reachable (`send`, `show`, `stop`) after a config change. It is a guard against mistakes, not a security boundary.
- **Limits**: at most 5 running subs per caller, and a sub starts no subagent, neither a sub nor a native one. Both keep cost and depth bounded.
- **Only the user's own files define subs.** A cloned repo's `[subagents]` would send the user's code to a provider and spend their money without consent, so it is ignored with a warning, as are environment variables ([`config-file.md`](../tech/config-file.md)).

On the caller's own harness, a definition becomes a native subagent instead: [`native-subagents.md`](native-subagents.md).

Related: [`subagents-use.md`](subagents-use.md), [`subagents-stop-with-caller.md`](subagents-stop-with-caller.md), [`subagents-panel.md`](subagents-panel.md), [`subagents-detached-blocks.md`](../tech/subagents-detached-blocks.md), [`subagents-ping.md`](../tech/subagents-ping.md), [`subagents-rights.md`](../tech/subagents-rights.md).

[docs/architecture.md](../../../../docs/architecture.md) §14.10; [docs/configuration.md](../../../../docs/configuration.md#subagents).
