# Codex adapter

Decided for 1.58.0 (`docs/architecture.md` §14.7): OpenAI's Codex CLI is an agent of its own, `agent.kind = "codex"`. The hidden `rexomp _codex` creates or resumes the session and runs `codex` on the pane's tty; one hook command, `rexomp _codex-hook`, handles every event.

- **Nothing typed into the terminal**: Codex loads hooks per session from its command line and accepts messages from outside, so nothing has to be typed or read on the screen. The user's keys and draft are never touched.
- **Pings through `codex queue`**: it wakes an idle session and waits for a running turn. It only says the message is stored, so a ping is done when the `UserPromptSubmit` hook sees its text. Codex keeps its queue on disk, so the runner takes rexomp's messages out of it when a session opens again and when Codex exits: otherwise a ping could be delivered twice. The cost is a delay of up to about 10 s. Connecting the TUI to an app-server run by rexomp would be faster, but that server is experimental.
- **The user may change conversation in the TUI**: the runner follows ([`runner-follows-conversation.md`](runner-follows-conversation.md)).
- **Session created before launch**: Codex has no flag for the session id and an idle session writes no file, so a short `codex app-server` call creates and names it.
- **`--no-daemon` always**: with Codex's shared server, a tab's commands see another tab's environment, so `rexomp` calls would act as the wrong pane.
- **Limited sandbox by default** (`agents.codex.sandbox = "workspace-write"`): Codex never asks for approvals here, so the sandbox is what keeps its commands from writing anywhere. A rexompTab writes in its worktree and exact paths of the main `.git`; that `.git`'s `hooks` and `config` stay read-only, since git later runs the programs they name outside the sandbox. The other roles only read the checkout. `danger-full-access` is a setting, for tools that write elsewhere. It prevents accidents and is not a security boundary: `rexomp term` and `rex` start commands outside it.
- **Relay**: `spawn`, `wrap`, `respawn`, `reinit` and `sync-main` need more than the sandbox allows, so the runner, outside it, runs those five for its agent, never a shell.
- **Folder trusted by flag**: rexomp trusts, for the session, the folders it starts Codex in. No trust dialog.
- **Never automatic**: Codex runs only when the user names it (`--agent`, a role's key or `agent.kind`, see [`agent-per-role.md`](../product/agent-per-role.md)). A `codex` found on the machine does not change which agent a user without the setting gets.
- **Nothing written in the user's Codex config**: everything goes through flags, to `codex app-server` too, which otherwise writes the folder's trust in `config.toml`.
- **Commands are the bare word `rx-<name>`**, first in the message: Codex rejects unknown `/` commands, and its TUI opens a list on `$` that swallows Enter, so `$rx-wrap` alone cannot be sent (`$rx-<name> <args>` still works).
- **Guards fail closed**: a write guard that crashes or times out blocks the call, and a launch where Codex does not take all of rexomp's hooks fails.

Known limits:

- After the user interrupts a turn, Codex starts no queued message until their next turn: pings wait, none is lost.
- Codex refuses `/fork` and `/side` to the roles whose permission profile comes from the command line (a master, for example). Kept: `workspace-write` would let them write in the main checkout.
- Service panes open only when the agent uses `rexomp term`, as its prompt asks: Codex has no background flag to rewrite.
- In the default sandbox, `git push -u` cannot save the upstream, tools that write caches outside the worktree fail, and so do `rexomp config set` from a rexompTab and `rexomp project script test init` from the setup agent.
- Only tokens are counted, not dollars.
- The role prompt is visible in `ps`.
- The app-server, hook and transcript formats are not promised stable: minimum version 0.180.0.
