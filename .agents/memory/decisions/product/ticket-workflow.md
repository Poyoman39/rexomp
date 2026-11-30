# Ticket workflow

Decided: each Notion source can carry workflow rules, optionally limited to tickets whose title contains a given text. `on_start` sets properties when a worktree is started from a ticket (for example a lifecycle to "Ongoing"). `on_finish` lists properties that must be filled before finishing (for example a root cause analysis) and may set properties once they are. Rexomp asks for confirmation before every write to Notion. The `/rexomp:finish` command has the agent draft the missing values from the work done, lets the user confirm or edit each one, writes them, then finishes the ticket and reports to the director.

What `on_finish` sets can depend on the value of another property (`set_by`, for example a lifecycle chosen from the reason of the issue). A rule can carry a `guide` the agent follows when drafting values, and can require a comment when the resulting state is not in a given list.
