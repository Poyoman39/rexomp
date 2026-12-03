# Dashboard templates

Decided: rexomp 1.0 embeds built-in dashboard panel templates, TOML fragments in the dashboard definition syntax. `rexomp dashboard templates` lists them, `rexomp dashboard templates <name>` prints one, and `rexomp dashboard preview <name>` renders it on embedded sample data. A template is never active until written: the dashboard agent (or the setup agent, through `rexomp dashboard edit`) copies the picked fragment into the user's staged `dashboard.toml`, adapts user values, adds its panel ids to the layouts (and, since 1.13, to the master's `panes`, see [`dashboard-rex-panes.md`](dashboard-rex-panes.md)), then runs `dashboard check` and `dashboard apply`.

The first two templates, `issues` and `worktrees`, port the rexomp 0.x Issues and Worktrees panels. The `issues` template reads the built-in `issues` plugin: one sub-panel per Notion source (`issues_stories`, `issues_feedback`), `issues_github` and `issues_reviews`, each hidden while its source is off (`hide_when = "meta.off"`); Start work (`w`) asks the master to start a rexompTab on the ticket or review. A third, `actions`, is a buttons bar for the top of the master view (Ask, Settings; see [`dashboard-command-buttons.md`](dashboard-command-buttons.md)).

A fourth, `triggers` (since 1.6.0), lists the triggers over `builtin:triggers` (see [`triggers.md`](triggers.md)).
