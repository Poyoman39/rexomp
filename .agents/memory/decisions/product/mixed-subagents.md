# Mixed subagents

Decided (1.61.0): an agent of any harness (omp, Claude Code, Codex, agy) can hand work to a subagent of any other harness and model, defined by the user in `[subagents.<name>]` with a `description`, an `agent` and optionally a `model` and an `effort`. It starts one with `rexomp sub <name> "<task>"`. In the code and the state such a subagent is a *sub*; the subagents a harness runs itself are *native*.

- Why: the best agent to talk to is not always the best one to write code. A tab can run on a fast agent and leave the code to a stronger model.
- **Opt-in.** Without an enabled definition, or with `subagents.use = "off"`, nothing changes: the same prompts byte for byte, the same hooks, tools and panes, no new inbox, panel, process or message. The reason is that most users run one harness and must not pay, in tokens or in noise, for a feature they do not use.
- **The definition chooses the harness and the model**, not the calling agent: it only picks a name from the descriptions. So [`agent-per-role.md`](agent-per-role.md)'s "agents never choose" still holds.
- **Limits**: at most 5 running subs per caller, and a sub starts no subagent, neither a sub nor a native one. Both keep cost and depth bounded.
- **Only the user's own files define subs.** A cloned repo's `[subagents]` would send the user's code to a provider and spend their money without consent, so it is ignored with a warning, as are environment variables ([`config-file.md`](../tech/config-file.md)).

Related: [`subagents-use.md`](subagents-use.md), [`subagents-stop-with-caller.md`](subagents-stop-with-caller.md), [`subagents-panel.md`](subagents-panel.md), [`subagents-detached-blocks.md`](../tech/subagents-detached-blocks.md), [`subagents-ping.md`](../tech/subagents-ping.md), [`subagents-rights.md`](../tech/subagents-rights.md).

[docs/architecture.md](../../../../docs/architecture.md) §14.10; [docs/configuration.md](../../../../docs/configuration.md#subagents).
