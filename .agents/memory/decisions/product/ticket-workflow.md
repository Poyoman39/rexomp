# Ticket workflow

Status: stale (rexomp 0.x only, compatibility removed 2026-12-15).

Status in rexomp 1.0: 0.x only, deferred with Notion tickets (R-N1): `rexomp ticket` and the `[prompts]` table are gone.

Decided: each Notion source can carry workflow rules, optionally limited to tickets whose title contains a given text. `on_start` sets properties when a worktree is started from a ticket (for example a lifecycle to "Ongoing"). `on_finish` lists properties that must be filled before finishing (for example a root cause analysis) and may set properties once they are. Rexomp asks for confirmation before every write to Notion. The `/rexomp:finish` command stays generic: drafting the missing values, confirming them with the user, writing them and finishing the ticket is asked for through the project's `prompts.finish` extra prompt (see [`command-prompts.md`](../tech/command-prompts.md)).

What `on_finish` sets can depend on the value of another property (`set_by`, for example a lifecycle chosen from the reason of the issue). A rule can carry a `guide` the agent follows when drafting values, and can require a comment when the resulting state is not in a given list.
