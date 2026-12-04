# Master role

Decided: the master talks with the user and works in its own thread with the user's normal omp tools, subagents included (for heavy work, so the thread is not blocked). Its rexomp-specific job is to detect a request that needs its own worktree (a code or project-file change) and route it to `/rx-spawn`; the repo-write guard blocks such changes for the master and its subagents. `/rx-ask` is never used automatically, only when the user explicitly asks for it.

Rexomp's prompts keep only what the tool needs (roles, memory writes through rexomp, wrap and ping mechanics). Workflow policy, such as routing questions to the ask agent, banning subagents or how to investigate, belongs to project rules or settings, not to rexomp's built-in prompts.
