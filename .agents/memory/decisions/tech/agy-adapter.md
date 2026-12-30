# agy adapter

Decided for 1.59.0 (`docs/architecture.md` §14.8): Google's Antigravity CLI is an agent of its own, `agent.kind = "agy"`, built on the Codex adapter's model ([`codex-adapter.md`](codex-adapter.md)). The hidden `rexomp _agy` creates or resumes the session and runs `agy` on the pane's tty; one hook command, `rexomp _agy-hook`, handles every event.

- **Pings through agy's local API, not typing** (`agentapi send-message`): it starts a turn when idle, joins a running turn at its next step, works after an interrupt, and keeps the user's half-typed draft, which typing would merge into the ping and send. It needs a token: rexomp chooses one with the hidden flag `--csrf_token`, so it reads no secret of agy's. The token shows in `ps`; accepted.
- **A ping is done when the transcript shows it**: the send only stores the message, and the hooks' payload does not carry it. Messages not delivered stay on agy's disk and would arrive after a reopen, so the runner withdraws them first and when agy exits, only the files it created itself: otherwise a ping could be delivered twice.
- **A role rule about pings**: agy presents them as system messages the user did not send. Without the rule, the model may ignore them.
- **Shell wrapper around the write guard**: agy's hooks fail open. A crash, a non-zero exit, a timeout or bad JSON lets the write through. So `PreToolUse` is `'<bin>' _agy-hook || printf '%s' '<deny>'`, and the program ends itself with an error before agy's timeout. Deny rules in the session's settings are a second layer that needs no hook.
- **No sandbox for rexompTabs**: agy's sandbox refuses commits in a worktree. They run as with Claude Code. The same goes for a trigger agent with a PR worktree.
- **Sandbox for the other roles**, with the main checkout denied. It also blocks unix sockets, which `rexomp` and `rex` need, so the hook lets one plain `rexomp` or `rex` command out, and forces every other command in, whatever the model asked. The command may be fed by one heredoc with a quoted delimiter (`<<'X'`, `<< 'X'`, `<<"X"`), whose text the shell does not expand. Daemons are the exception: they run through `rexomp term`, which needs a socket. Approved, with the same status as a `rexomp term` the agent writes itself.
- **Git config readable in that sandbox** (1.61.0): agy hides `~/.config`, so `git status` and `git diff` failed for a user whose git config includes a file there. The sandboxed roles may read `~/.config/git` and `$XDG_CONFIG_HOME/git`, except git's `credentials` file.
- **`run_workflow` refused for those roles**: it runs arbitrary Python, wrote files despite the sandbox and the deny rule, and the hook sees only one call. rexompTabs have no sandbox to get around, so they keep it.
- **Subagents forced to type `self`**: on a real account, agy runs no hook in `research` subagents nor in types made with `define_subagent`, so they had no guard, no forced sandbox and no pane. `research` becomes `self` with a read-only instruction, for every role. The sandboxed roles get `self` for any type and may not call `define_subagent`. A rexompTab keeps the user's own types.
- **`--no-server` always**: hooks and environment are proven only with a session's own process; a shared server could give one tab another tab's environment, as with Codex.
- **Session created before launch** (`agy acp`): agy has no flag to choose an id for a new session, and an unknown id silently opens a new one. For the same reason a resume first checks that the transcript exists.
- **One package per session**, real files: hooks, the role prompt as rules, the `/rx-*` commands as skills only the user can start. agy ignores links that leave the folder, and cuts a rule above 24,000 bytes, so a long prompt is split.
- **`PI_SESSION_ID` set to the launched session's id**: it does not change with the conversation, so the wrap instructions read agy's `ANTIGRAVITY_ROOT_CONVERSATION_ID` first.
- **Never automatic**, and **nothing written in the user's agy or Gemini settings**: trust and deny rules are passed by flag. A key passed by flag replaces the user's whole key, so the user's own permission rules are read and passed along. No `statusLine`, which would replace the user's.

Known limits:

- The sandbox prevents accidents and is not a security boundary: folders other than the main checkout stay writable, and daemons, `rexomp term` and `rex` run commands outside it.
- agy starts no turn for a message sent to a session that has had none: on a new master, pings and "deliver now" wait for the user's first turn. Accepted.
- No hook fires when the user interrupts a turn, so working and idle come from agy's OSC 7501, not from the hooks.
- The todo depends on the model: some rarely call `update_steps`.
- A rexompTab's custom subagent types run without guards nor pane, and `/swarm` workers are untested.
- The agent sees the package as a second workspace folder.
- Only tokens are counted, not dollars.
- `--csrf_token` is hidden and `agentapi` thinly documented: minimum version 1.6.4.
