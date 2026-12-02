# Onboarding settings: simple mode first

Decided: the `settings` step of `rexomp onboard` opens in simple mode (`docs/architecture.md` §19). Each schema key carries a `simple` flag next to its `since`: every Bool and Enum key is simple, plus `user.name` and `user.language`; every `models.*` key and every free-text technical key (templates, paths, commands, Int, lists) is advanced. A plugin's Bool settings are simple, its Str settings advanced. `a` toggles advanced mode, which lists every key as before.

Two buttons sit beside Continue: `c` Open config opens the global config file (`~/.config/rexomp/config.toml`) in the configured editor, creating it empty when missing; `d` Open defaults regenerates a read-only `defaults.toml` in the project's state dir from the schema and the built-in defaults (`v`, then every key under its description) and opens it the same way.
