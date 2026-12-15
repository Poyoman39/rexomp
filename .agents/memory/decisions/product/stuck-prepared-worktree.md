# Stuck prepared worktree

Status: stale (rexomp 0.x only, compatibility removed 2026-12-15).

Status in rexomp 1.0: 0.x only, deferred with the assistant ([`assistant.md`](assistant.md)).

Decided: when a prepared worktree's agent is idle, or waits for an answer to a question, without having reported, for at least `assistant.stuck_minutes` (default 5), the assistant types one line into the director pane with the branch, how long it has waited and the agent's omp address. Each idle episode is reported once; a new one after the agent moves again is reported again. The director reads what the agent last said and answers it when the prepared worktree's rules allow (it never commits, pushes, opens a pull request, writes to Notion or replies on Slack); otherwise it tells the user in one line what the worktree needs.
