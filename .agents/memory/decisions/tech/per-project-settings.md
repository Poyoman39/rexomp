# Per-project settings

Decided for rexomp (`docs/architecture.md` §12.3): per-project settings are layers of the merged configuration: the repo's `.rexomp/config.toml` (a shared default, below the user's layers), the `[projects."<root path>"]` table of the global file and the file `$XDG_CONFIG_HOME/rexomp/projects/<project>/config.toml`. They deep-merge over the global settings, so a project sets only the keys it changes, and `plugins.enabled` turns modules on and off.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

A config file can hold per-project entries under `[projects."<folder>"]`. The project is the root of the main git worktree, so every worktree of a project uses the same entry. A project entry's tables (such as `notion` or `github`) replace the top-level tables of the same name, without deep merging. An empty table turns the feature off for that project (for example `notion = {}` for a project that does not use Notion), while an absent table keeps the top-level one.
