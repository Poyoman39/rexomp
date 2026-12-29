# Configuration file

Decided for rexomp (`docs/architecture.md` §12.3): configuration is layered TOML, merged in order, later wins: built-in defaults; the repo's `<root>/.rexomp/config.toml`, the project's shared default; `$XDG_CONFIG_HOME/rexomp/config.toml`; its `[projects."<root>"]` table; `$XDG_CONFIG_HOME/rexomp/projects/<project>/config.toml`; environment variables `REXOMP_<SECTION>__<KEY>`. Tables deep-merge, scalars and arrays replace, unknown keys warn once, and a missing file is never an error. The repo's `.rexomp/` mirrors the user's project dir (`config.toml` and the project scripts), and the user's files override it; its scripts need the user's trust ([`repo-script-trust.md`](repo-script-trust.md)). 0.x's `.rexomp.toml` is ignored by rexomp.

One section is not layered like the others: `[subagents]` comes from the user's own files only. The repo's is ignored with a warning, and so are `REXOMP_SUBAGENTS__*` variables, since a definition sends the user's code to a provider and spends their money ([`mixed-subagents.md`](../product/mixed-subagents.md)).

Since 1.63.1, new panes get the environment overrides of the process that opens them, because a tab and its children otherwise ignored what their master was started with; not those that would widen what an agent may run or write (Codex's sandbox, the editor's command, the worktree tasks), nor `plugins.*` or secrets, since a pane's command is public.

The repo layer reverses Jonas's earlier decision that there is no config file in the repo (no layer could come from a repository). Johan decided the reversal on 2026-12-02, with trust of repo scripts as the safeguard.

An invalid value or file never blocks: the value or file is ignored with its location, and the lower layers apply. Rexomp writes the user's config only on request, through `rexomp config set|unset|undo`, `rexomp plugin enable|disable` and `rexomp project script set|rm|undo`, validated and with history; these never write the repo's `.rexomp/`. It shares the global file with rexomp 0.x and ignores the 0.x settings with a note.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Settings live in a TOML file, the format of the Rust ecosystem, which handles lists and nested filters without escaping. Rexomp looks for `./.rexomp.toml`, then `<git root>/.rexomp.toml`, then `~/.config/rexomp/config.toml` (or `$XDG_CONFIG_HOME/rexomp/config.toml`); the first file found wins, without merging. `REXOMP_NOTION_TOKEN` in the environment overrides the token of the file. The file holds a token, so Rexomp writes it with mode `0600`, and `.rexomp.toml` is git-ignored. This replaces an earlier `.env` file, dropped because nested JSON filters had to be quoted and could not contain an apostrophe.
