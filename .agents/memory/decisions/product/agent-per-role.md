# Agent per role and per spawn

Decided (1.60.0): the user can choose the agent (`omp`, `claude`, `codex`, `agy`) per role and per spawn, not only per project. Keys: `agent.master`, `agent.rexomp_tab`, `agent.ask`, `agent.setup`, `agent.dashboard`, `agent.trigger`. Flags: `rexomp spawn … --agent <kind>` (children too) and `rexomp ask … --agent <kind>`.

- Why: different agents suit different roles, for example a sandboxed one for asks, which must not change code, and another one for rexompTabs.
- **Order**: the flag, the role's key, `agent.kind`, then the first of omp and Claude Code installed. A role's key wins over `agent.kind` whatever the config layer.
- **No silent fallback**: an agent named by the flag or a key but not installed is refused, with its name and where the choice came from. Another agent would run with other models, costs and write limits than the user chose, without them knowing. A spawn or an ask is refused before anything is created, so there is nothing to clean up.
- **A child does not inherit its parent's agent**: it is a rexompTab like any other, so one rule tells which agent runs, and a one-time `--agent` on the parent does not spread to its children.
- **At launch for the master** (1.61.0): `rexomp --agent <kind> --model <model>` (and `rexomp master`) starts one fresh master with them, same order and refusals, without changing the config.
- **The recorded agent wins afterwards**: respawn, resume, restart and the dashboard use the agent a master or tab started with, since its session belongs to that agent. So `rexomp resume` takes no `--agent`, and a changed `agent.master` applies to the next fresh master only.
- **A one-off model is recorded too** (1.61.0 for masters): resume and restart reuse the `--model` a master started with, so a restart, for example after an update, does not change the model the user picked. `rexomp resume --model` replaces it.
- **Agents never choose**: they pass `--agent` or `--model` only when the user asks for an agent or a model. A child's approval shows the agent when one was named.
- **Subagents the user defines are apart** (1.61.0): their definition names the agent and the model, and agents start them by themselves ([`mixed-subagents.md`](mixed-subagents.md)).
- `--model` and each role's model and effort belong to the chosen agent.
- A change to an agent's features updates both comparison tables: `README.md` (short) and `docs/configuration.md` (detailed), same rows in the same order.

[docs/architecture.md](../../../../docs/architecture.md) §14.9; [docs/configuration.md](../../../../docs/configuration.md#per-role-and-per-spawn).
