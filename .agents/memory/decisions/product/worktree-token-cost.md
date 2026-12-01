# Worktree token cost

Decided: each worktree shows the tokens and cost spent by its omp agent, for example `2.4M tokens · $3.12` (tokens compacted with `k`/`M`, cost with 2 decimals). No session file or zero usage shows nothing.

- Work pane: in the `Progress` heading, `Progress · 2.4M tokens · $3.12`.
- Preview Worktrees list: at the end of the row, in dark gray, after the diffstat. Removed worktrees show nothing.

Only the newest omp session of the worktree counts: its `.jsonl` file plus every `.jsonl` in its subagent directory (same name without the extension).
Every usage line is summed: assistant `message.usage` and top-level `usage` (side calls). Tokens are `totalTokens`, cache reads and writes included; cost is `cost.total`.
