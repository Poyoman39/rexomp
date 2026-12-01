# Subagent panes

Decided for rexomp 0.x: every omp that rexomp launches (the director tab, worktree tabs, setup) loads a small omp extension, embedded in the binary, written next to the plugin folder (`omp-plugin/rexomp-extension`) at each launch and passed with `-e <dir>`. Its hooks act only in subagent sessions (`ctx.agent.kind === "sub"`, not the `advisor`) when `REX_BLOCK` is set, so they cover task subagents and `/vibe` worker sessions alike.

- `agent_start`, first time for a session: `rex split` below the launching pane, without focus, labelled `<agent id> · ● working`, running `rexomp view <transcript>`. The transcript is `ctx.sessionManager.getSessionFile()`; `rexomp view` prints it and follows it live. The new block id is kept per session id.
- `agent_start` again: the pane is renamed `<agent id> · ● working`.
- `agent_end`: renamed `<agent id> · ○ idle`.
- `session_shutdown`: the pane is closed.

A finished task subagent therefore stays as an idle pane until omp parks it after `task.agentIdleTtlMs`. The hooks never wait for `rex`: calls are fire-and-forget, errors are ignored, and a rename or close waits for the pending split so it targets the new block.
