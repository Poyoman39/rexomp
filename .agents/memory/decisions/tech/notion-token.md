# Notion access

Status in rexomp 1.0: 0.x only. `[notion]` is ignored with a note; Notion is deferred to a Notion plugin (R-N1).

Decided: Rexomp reads Notion with an internal integration token, not the Notion MCP server. The `[notion]` table of the config holds the `token` and a list of `[[notion.sources]]`, each a `database` id and a `filter`, written in TOML and sent as the JSON `filter` of `POST /v1/databases/<id>/query` (API version `2022-06-28`). The preview queries each source and lists its tickets under the database title.
