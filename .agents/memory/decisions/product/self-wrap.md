# A rexompTab wraps itself

Decided: a rexompTab may run its own wrap, with no slash command. It wraps when the work has landed the way the project delivers it and the brief or the user asks for it, or when the user says the work is cancelled or abandoned; otherwise it suggests wrapping.

- The wrap steps live once, in `omp-extension/skills/rx-cli/wrap.md` (`skill://rx-cli/wrap.md`). `/rx-wrap` and the rexompTab prompt both point to it.
- `rexomp wrap` refusals are unchanged (uncommitted or unpushed work, a PR not merged with `success`, a missing child slug): the agent shows why and asks the user, and never discards work.

Why: an agent cannot type a slash command, so a prompt that only said "suggest `/rx-wrap`" made rexompTabs refuse to wrap when the brief asked them to.
