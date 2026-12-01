---
name: rexomp-config
description: Read and change Rexomp settings when the user asks.
---
# Rexomp Config

A skill to read and modify Rexomp's configuration file when the user requests changes like "make the preview wider" or "use VS Code as the editor".

## Rules

- Edit the file currently in effect; never create a new `.rexomp.toml` in a repository unless the user explicitly asks. Creating a new file would shadow the global config.
- Keep the TOML valid and all existing content untouched except the parts you change.
- Never write secrets (Notion token): point the user to `REXOMP_NOTION_TOKEN` environment variable or `rexomp setup` to set it up securely.
- Tell the user which file changed.
- The preview pane and Work pane reload data on their next refresh interval (every `preview.refresh_seconds` and `work.refresh_seconds` respectively), but config changes are applied only when Rexomp restarts or a new worktree tab opens.
