# Configuration file

Decided for rexomp (`docs/architecture.md` §12.3): configuration is layered TOML, merged in order, later wins: built-in defaults; `$XDG_CONFIG_HOME/rexomp/config.toml`; its `[projects."<root>"]` table; `$XDG_CONFIG_HOME/rexomp/projects/<project>/config.toml`; environment variables `REXOMP_<SECTION>__<KEY>`. Tables deep-merge, scalars and arrays replace, unknown keys warn once, and a missing file is never an error. Jonas decided there is no config file in the repo: no layer can come from a repository, and 0.x's `.rexomp.toml` is ignored by rexomp.

An invalid value or file never blocks: the value or file is ignored with its location, and the lower layers apply. Rexomp writes the user's config only on request, through `rexomp config set|unset|undo`, `rexomp plugin enable|disable` and `rexomp project script set|rm|undo`, validated and with history. It shares the global file with rexomp 0.x and ignores the 0.x settings with a note.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Settings live in a TOML file, the format of the Rust ecosystem, which handles lists and nested filters without escaping. Rexomp looks for `./.rexomp.toml`, then `<git root>/.rexomp.toml`, then `~/.config/rexomp/config.toml` (or `$XDG_CONFIG_HOME/rexomp/config.toml`); the first file found wins, without merging. `REXOMP_NOTION_TOKEN` in the environment overrides the token of the file. The file holds a token, so Rexomp writes it with mode `0600`, and `.rexomp.toml` is git-ignored. This replaces an earlier `.env` file, dropped because nested JSON filters had to be quoted and could not contain an apostrophe.
