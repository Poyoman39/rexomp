# Notion access

Decided for rexomp 1.0: the built-in `issues` plugin reads Notion with an internal integration token. It takes the token from env `NOTION_TOKEN`, then env `REXOMP_NOTION_TOKEN`, then the `plugins.issues.notion_token` key, and never logs or prints it. Each `[plugins.issues.notion.<id>]` source has a `database` id and a `filter` in TOML, sent as the JSON `filter` of `POST /v1/databases/<id>/query` (API version `2022-06-28`). `[notion]` is ignored with a note.

## Superseded: rexomp 0.x

 Rexomp reads Notion with an internal integration token, not the Notion MCP server. The `[notion]` table of the config holds the `token` and a list of `[[notion.sources]]`, each a `database` id and a `filter`, written in TOML and sent as the JSON `filter` of `POST /v1/databases/<id>/query` (API version `2022-06-28`). The preview queries each source and lists its tickets under the database title.
