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

- `REXOMP_NOTION_TOKEN`: an internal integration token; share the database with that integration.
- `REXOMP_NOTION_DATABASE`: the database id, from its URL.
- `REXOMP_NOTION_USER`: your Notion user id, from the Notion API `/v1/users`.
- `REXOMP_NOTION_ASSIGNEE`: the name of the people property holding the assignee (default `Assignee`).

```sh
REXOMP_NOTION_TOKEN=ntn_xxxxxxxxxxxx
REXOMP_NOTION_DATABASE=0123456789abcdef0123456789abcdef
REXOMP_NOTION_USER=01234567-89ab-cdef-0123-456789abcdef
```

## Notion setup

Run `rexomp setup`: an agent creates the token, finds your ids and writes `~/.rexomp`, asking before anything it does in Notion.

### Manual setup

Choosing `[m]anual` on first start asks for the token, then lists your databases, people and people properties so you pick each by number. To set the values by hand:

1. `REXOMP_NOTION_TOKEN`: create an internal integration at [notion.so/profile/integrations](https://www.notion.so/profile/integrations) ([guide](https://developers.notion.com/docs/create-a-notion-integration)) and copy its secret. Then share the database with it: database `…` menu → Connections → add the integration.
   A dashboard usually shows linked views: connect the integration to the **source** database (`…` → Source on the view, then `…` → Connections).
2. `REXOMP_NOTION_DATABASE`: open the database as a full page and copy the 32-character id from its URL, `notion.so/<workspace>/<DATABASE_ID>?v=…` ([reference](https://developers.notion.com/reference/retrieve-a-database)).
3. `REXOMP_NOTION_USER`: run the command below and copy the `id` of the entry with your name ([reference](https://developers.notion.com/reference/get-users)). If it is refused, enable "Read user information" in the integration's Capabilities.
   ```sh
   curl -s https://api.notion.com/v1/users -H "Authorization: Bearer $REXOMP_NOTION_TOKEN" -H "Notion-Version: 2022-06-28"
   ```
4. `REXOMP_NOTION_ASSIGNEE`: the exact name of the database's people column; leave it out if it is `Assignee`.

## License

LGPL v3: see [COPYING.LESSER](COPYING.LESSER) and [COPYING](COPYING).
