# Notion access

Decided: Rexomp reads Notion with an internal integration token, not the Notion MCP server. Configuration comes from the `.rexomp` file or the environment (see config-file.md): `REXOMP_NOTION_TOKEN`, `REXOMP_NOTION_DATABASE`, `REXOMP_NOTION_USER` (the user's Notion id) and `REXOMP_NOTION_ASSIGNEE` (the people property, default `Assignee`). The preview queries the database for pages whose assignee contains that user (`POST /v1/databases/<id>/query`, API version `2022-06-28`, first 100 results) and shows their titles.
