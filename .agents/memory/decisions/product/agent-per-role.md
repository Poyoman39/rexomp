# Agent per role and per spawn

Decided (1.60.0): the user can choose the agent (`omp`, `claude`, `codex`, `agy`) per role and per spawn, not only per project. Keys: `agent.master`, `agent.rexomp_tab`, `agent.child_tab` (1.63.0), `agent.ask`, `agent.setup`, `agent.dashboard`, `agent.trigger`. Flags: `rexomp spawn … --agent <kind>` (children too) and `rexomp ask … --agent <kind>`.

- Why: different agents suit different roles, for example a sandboxed one for asks, which must not change code, and another one for rexompTabs.
- **Order**: the flag, the role's key, `agent.kind`, then the first of omp and Claude Code installed. A role's key wins over `agent.kind` whatever the config layer.
- **No silent fallback**: an agent named by the flag or a key but not installed is refused, with its name and where the choice came from. Another agent would run with other models, costs and write limits than the user chose, without them knowing. A spawn or an ask is refused before anything is created, so there is nothing to clean up.
- **A child does not inherit its parent's agent**: a one-time `--agent` on the parent does not spread to its children.
- **Children have their own settings role** (1.63.0): `child_tab`, for the agent, the model and the effort. Each key left out falls back to `rexomp_tab`'s, then to the usual default, so nothing changes for who does not set it. Why: the user wants top-level tabs on one agent and their children on another, without naming it at each spawn. `child_tab` is a settings role only: `REXOMP_ROLE`, the records, the hooks and the commands keep `rexomp_tab`, since a child behaves like any rexompTab.
- **At launch for the master** (1.61.0): `rexomp --agent <kind> --model <model>` (and `rexomp master`) starts one fresh master with them, same order and refusals, without changing the config.
- **The recorded agent wins afterwards**: respawn, resume, restart and the dashboard use the agent a master or tab started with, since its session belongs to that agent. So `rexomp resume` takes no `--agent`, and a changed `agent.master` applies to the next fresh master only.
- **Model and effort are frozen too** (1.63.0): a master or tab records those it starts with, whether they come from a flag or from the config, and every reopening uses them. `--model` and `--effort` on resume and respawn replace the recorded value, each alone. Why: a restart, for example after an update, or a respawn must not change the model in the middle of a task because the config changed for other work. Before, only a `--model` given at the start was recorded (1.61.0 for masters), and the rest was read again each time. Records older than 1.63.0 keep that behavior. An omp `@role` is frozen by its name: the model behind it stays omp's to change.
- **The subagent policy is not frozen**: see [`subagents-use.md`](subagents-use.md).
- **Agents never choose**: they pass `--agent`, `--model` or `--effort` only when the user asks for an agent, a model or an effort. A child's approval shows the agent when one was named.
- **Subagents the user defines are apart** (1.61.0): their definition names the agent and the model, and agents start them by themselves ([`mixed-subagents.md`](mixed-subagents.md)).
- `--model` and each role's model and effort belong to the chosen agent.
- A change to an agent's features updates both comparison tables: `README.md` (short) and `docs/configuration.md` (detailed), same rows in the same order.

[docs/architecture.md](../../../../docs/architecture.md) §14.9; [docs/configuration.md](../../../../docs/configuration.md#per-role-and-per-spawn).
