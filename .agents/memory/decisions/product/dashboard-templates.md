# Dashboard templates

Decided: rexomp 1.0 embeds built-in dashboard panel templates, TOML fragments in the dashboard definition syntax. `rexomp dashboard templates` lists them, `rexomp dashboard templates <name>` prints one, and `rexomp dashboard preview <name>` renders it on embedded sample data. A template is never active until written: the dashboard agent (or the setup agent, through `rexomp dashboard edit`) copies the picked fragment into the user's staged `dashboard.toml`, adapts user values, adds its panel ids to the layouts, then runs `dashboard check` and `dashboard apply`.

The first two templates, `issues` and `worktrees`, port the rexomp 0.x Issues and Worktrees panels. Notion tickets and review requests come from command sources, since 1.0 has no built-in Notion or review-request source. A third, `actions`, is a buttons bar for the top of the master view (Ask, Customize, Settings; see [`dashboard-command-buttons.md`](dashboard-command-buttons.md)).
