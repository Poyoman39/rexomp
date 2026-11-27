# Notion tickets in practice

Observed on a real team dashboard:
- A user's tickets are spread over several databases (for example stories, bugs and roadmap items), not one.
- Each database has its own title property, its own assignee property and its own status property, which may be a `select` or a `status`, with different option values.
- Dashboard views filter on a fixed user id, never on "me", and a view's filter is split between its main filter and its filter pills.

So Rexomp must accept several databases, each with its own assignee property and its own list of "open" status values.
