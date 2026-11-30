<p align="center"><img src="assets/pistache.png" alt="Pistache, the Rexomp mascot" width="160"></p>

# Rexomp

Lightweight Rust workflow hub on top of Rex and omp: worktrees, quick tasks and Notion tickets.

## Install

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Poyoman39/rexomp/releases/latest/download/rexomp-installer.sh | sh
```

[Rex](https://www.superlogical.com/rex/docs) and [omp](https://github.com/can1357/oh-my-pi) must be installed.

Rexomp updates itself each time it starts.

## Usage

Run these inside a Rex terminal, from a git repository:

- `rexomp`: sets up the session, with the director (omp) on the left and the preview on the right.
- `rexomp preview`: shows your Notion tickets and the active worktrees (`q` quits).
- `rexomp worktree new <branch>`: creates `../<project>-<branch>` on a new branch and opens it in a new tab running omp.
- `rexomp report <message>`: types a message into the director pane.
- `rexomp setup`: an agent sets up Notion and writes `~/.rexomp` (see [Notion setup](#notion-setup)).

Settings come from a `.rexomp` file (`.env` format), looked up in the current directory, then the git root, then `~/.rexomp`; the first one found wins. Real environment variables override it. When none exists, `rexomp` offers to create `~/.rexomp`.

- `REXOMP_NOTION_TOKEN`: an internal integration token.
- `REXOMP_NOTION_<n>_DATABASE` and `REXOMP_NOTION_<n>_FILTER`: one source per database, numbered from 1. The filter is the `filter` of a [database query](https://developers.notion.com/reference/post-database-query), with property names, in single quotes.

```sh
REXOMP_NOTION_TOKEN=ntn_xxxxxxxxxxxx
REXOMP_NOTION_1_DATABASE=0123456789abcdef0123456789abcdef
REXOMP_NOTION_1_FILTER='{"and":[{"property":"Dev","people":{"contains":"<user id>"}},{"property":"Lifecycle","select":{"equals":"Ongoing"}}]}'
REXOMP_NOTION_2_DATABASE=fedcba9876543210fedcba9876543210
REXOMP_NOTION_2_FILTER='{"property":"Assignee","people":{"contains":"<user id>"}}'
```

## Notion setup

Run `rexomp setup`: an agent asks for the link of the Notion page where you see your issues, reads its views, turns the ones you pick into sources, creates the token and writes `~/.rexomp`, asking before anything it does in Notion.

### Manual setup

Choosing `[m]anual` on first start asks for the token, then lists your people, databases and people properties so you pick each by number; each source filters on you in the chosen property. To set the values by hand:

1. Token: create an internal integration at [notion.so/profile/integrations](https://www.notion.so/profile/integrations) ([guide](https://developers.notion.com/docs/create-a-notion-integration)) and copy its secret. Connect it to each database: `…` menu → Connections. A dashboard usually shows linked views: connect the **source** database (`…` → Source on the view).
2. Database id: open the database as a full page and copy the 32-character id from its URL, `notion.so/<workspace>/<DATABASE_ID>?v=…`.
3. Your user id, for people filters: copy the `id` of your entry below ([reference](https://developers.notion.com/reference/get-users)). If it is refused, enable "Read user information" in the integration's Capabilities.
   ```sh
   curl -s https://api.notion.com/v1/users -H "Authorization: Bearer $REXOMP_NOTION_TOKEN" -H "Notion-Version: 2022-06-28"
   ```
4. Filter: write it with the database's property names ([filter reference](https://developers.notion.com/reference/post-database-query-filter)).

## License

LGPL v3: see [COPYING.LESSER](COPYING.LESSER) and [COPYING](COPYING).
