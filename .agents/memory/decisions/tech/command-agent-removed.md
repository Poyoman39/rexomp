# The `command` agent is removed

Decided (1.60.0): `agent.kind = "command"` (any terminal agent, `agents.command.argv`, run behind the pty proxy `rexomp _proxy`) is removed completely. The agents are omp, Claude Code, Codex and Antigravity (`agy`).

- Why: the dedicated adapters now cover the need. The proxy typed messages into the terminal and guessed when the agent was idle; it had no write guards, session resume, transcript readers or `/rx-*` commands.
- **Old config**: starting an agent from a key that says `command` is refused, with the file and position of the key and the `rexomp config set agent.kind <agent>` line that fixes it. Never replaced by another agent (see [`agent-per-role.md`](../product/agent-per-role.md)), and the file is not rewritten. `[agents.command]` alone only gives a warning.
- **Old recorded tab or master**: respawn and resume are refused, and say to wrap the tab or spawn a new one, or to start a new master. `rexomp restart` leaves such panes open, since they could not come back. `ls`, the dashboard and wrap still work.
- `docs/architecture.md` keeps the number §14.6 for a one-line note, because code and notes point to §14.7 and §14.8.
