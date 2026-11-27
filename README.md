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

The preview reads Notion from these environment variables:

- `REXOMP_NOTION_TOKEN`: an internal integration token; share the database with that integration.
- `REXOMP_NOTION_DATABASE`: the database id, from its URL.
- `REXOMP_NOTION_USER`: your Notion user id, from the Notion API `/v1/users`.
- `REXOMP_NOTION_ASSIGNEE`: the name of the people property holding the assignee (default `Assignee`).

## License

LGPL v3: see [COPYING.LESSER](COPYING.LESSER) and [COPYING](COPYING).
