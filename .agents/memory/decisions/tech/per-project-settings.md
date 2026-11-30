# Per-project settings

Decided: a config file can hold per-project entries under `[projects."<folder>"]`. The project is the root of the main git worktree, so every worktree of a project uses the same entry. A project entry's tables replace the top-level tables of the same name, without deep merging. An empty table turns the feature off for that project (for example `notion = {}` for a project without an issue tracker), while an absent table keeps the top-level one.
