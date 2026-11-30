# Notion access

Decided: Rexomp reads Notion with an internal integration token (`REXOMP_NOTION_TOKEN`), not the Notion MCP server. Tickets come from a numbered list of sources, each a database and a public API filter: `REXOMP_NOTION_<N>_DATABASE` and `REXOMP_NOTION_<N>_FILTER` (the JSON `filter` of `POST /v1/databases/<id>/query`, API version `2022-06-28`), read from 1 upward until one is missing. The preview queries each source and lists its tickets under the database title.
