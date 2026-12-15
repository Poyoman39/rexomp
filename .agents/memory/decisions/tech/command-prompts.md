# Command prompts

Status: stale (rexomp 0.x only, compatibility removed 2026-12-15).

Status in rexomp 1.0: 0.x only. `[prompts]` is ignored with a note, and the commands are the fixed `omp-extension/commands/rx-*.md`, with no extra prompts.

Decided: the config's `[prompts]` table holds extra instructions per plugin command, keyed by command name (`finish`, `new-worktree`). When the plugin is installed, each extra prompt is appended to its command's text after a blank line, then `{{rexomp}}` is replaced by the executable path, so extra prompts can call Rexomp. A project entry's `prompts` table replaces the top-level one, like every other table. The built-in commands stay generic (for example `/rexomp:finish` only finishes the work and reports); project-specific steps such as a ticket workflow live in the project's prompts.

The `worktree` key is not a command: it is appended, after a blank line, to the system prompt of the agent opened for a normal worktree, never for a prepared worktree (which keeps its no-commit rule). A project entry overrides it like the other keys.
