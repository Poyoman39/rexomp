# Notion

The preview lists the Notion tickets you choose, and `Start work` on a ticket creates a worktree for it.

## Setup with an agent

Run `rexomp setup`: an agent asks for the link of the Notion page where you see your issues, reads its views, turns the ones you pick into sources, creates the token and writes `~/.config/rexomp/config.toml`, asking before anything it does in Notion. It can reuse the token and user id of an old `~/.rexomp`.

## Manual setup

Choosing `[m]anual` on first start asks for the token, then lists your people, databases and people properties so you pick each by number; each source filters on you in the chosen property. It writes `~/.config/rexomp/config.toml` and never overwrites an existing one. To set the values by hand:

1. Token: create an internal integration at [notion.so/profile/integrations](https://www.notion.so/profile/integrations) ([guide](https://developers.notion.com/docs/create-a-notion-integration)) and copy its secret. Connect it to each database: `…` menu → Connections. A dashboard usually shows linked views: connect the **source** database (`…` → Source on the view).
2. Database id: open the database as a full page and copy the 32-character id from its URL, `notion.so/<workspace>/<DATABASE_ID>?v=…`.
3. Your user id, for people filters: copy the `id` of your entry below ([reference](https://developers.notion.com/reference/get-users)). If it is refused, enable "Read user information" in the integration's Capabilities.
   ```sh
   curl -s https://api.notion.com/v1/users -H "Authorization: Bearer $REXOMP_NOTION_TOKEN" -H "Notion-Version: 2022-06-28"
   ```
4. Filter: write it with the database's property names ([filter reference](https://developers.notion.com/reference/post-database-query-filter)).

## Sources

Each `[[notion.sources]]` is a database id and the `filter` of a [database query](https://developers.notion.com/reference/post-database-query), written in TOML with property names:

```toml
[notion]
token = "ntn_xxxxxxxxxxxx"

[[notion.sources]]
database = "0123456789abcdef0123456789abcdef"
filter = { and = [
  { property = "Dev", people = { contains = "<user id>" } },
  { property = "Status", select = { equals = "In progress" } },
] }

[[notion.sources]]
database = "fedcba9876543210fedcba9876543210"
filter = { property = "Assignee", people = { contains = "<user id>" } }
```

`REXOMP_NOTION_TOKEN` in the environment overrides `notion.token`. An empty `notion = {}` in a [per-project entry](configuration.md#per-project-settings) turns Notion off for that project.

## Ticket workflow

Optional, per source: what to change on a ticket when work starts and when it finishes. Every write asks for a confirmation first: `[y/N]` in a terminal; without one (an agent), the command prints the change, refuses and exits 1 until it is rerun with `--yes`, which agents pass only after asking you.

```toml
[[notion.sources.workflow]]
title_contains = "support#"
on_start = { set = { Status = { select = { name = "In progress" } } } }

[notion.sources.workflow.on_finish]
require = ["Reason", "Root Cause"]
guide = "How to word the values."
comment_unless = ["Fixed next deploy"]
set_by = { property = "Reason", values = { "code bug" = { Status = { select = { name = "Fixed next deploy" } } } } }
```

- `on_start.set` is applied when a worktree starts from that ticket (preview `Start work`, `worktree new --ticket`).
- `rexomp ticket finish` refuses while a `require`d property is empty, then applies `on_finish.set` and the `set_by` entry matching the current value of its property.
- `rexomp ticket show`, `ticket set <property> <json>` and `ticket comment <text>` read and write the worktree's ticket; `/rexomp:finish` can walk through them when a `prompts.finish` extra prompt asks it to, for example: `finish = "Run {{rexomp}} ticket show, draft the empty required fields, confirm them with me, write them with {{rexomp}} ticket set, then run {{rexomp}} ticket finish."`
- Values are Notion API property values. Writes need the integration's "Update content" capability, comments "Insert comments".
