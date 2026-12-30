# A runner follows the conversation the user sees

Decided (`docs/architecture.md` §6.4, §14.7, §14.8): pings, resume, restart and the transcript readers use the conversation the agent's TUI shows now, not the one rexomp launched. For Codex and agy, that conversation is in `sessions/<block>.json`, which the runner watches. omp and Claude Code follow it in their extension.

- **Why**: in a real session, a user opened a new conversation inside Codex. The runner kept the first id, `codex queue` accepted the ping for it, and nobody ever read it. Nothing was logged.
- **On a switch**, what is still queued in the old conversation is taken back and delivered in the new one. A ping twice is better than a ping lost.
- **In doubt, wait**: when Codex opened another conversation that has no turn yet, pings stay in `new/` until the user's first message. A ping sent to the old one would run where nobody looks.
- **An unread ping is logged** once, after 2 minutes with an idle agent. An accepted send is not a delivery.

Rejected:

- **Watching for new rollouts** (Codex): `/new` writes none before the first turn, and a second Codex in the same folder writes the same kind. The thread locks appear at once, and `lsof` says which process holds them.
- **Trusting the hooks alone**: they run only at the next turn. A message queued in the conversation the user left starts a hidden turn there, whose hooks look like the main conversation's, and so do those of agy's `/btw` and Codex's `/review`. So rexomp's own messages never count as a switch, Codex's rollout must describe a main conversation, and agy's log decides for agy.
- **Delivering in a new Codex conversation before its first turn**: `codex queue` refuses a thread without a rollout.

Known limits: a ping the agent takes in the instant of the switch runs in the old conversation. The lock files of Codex and the log line of agy are not promised stable; without them, the switch is seen later, at a turn, and agy's `/fork` and `/resume` not at all.
