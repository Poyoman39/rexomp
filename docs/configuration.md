# Configuration

You never edit rexomp's files by hand: ask any rexomp agent, or open `/rx-config`, and it changes them with `rexomp config set|unset|undo` and `rexomp project script set`, validated and with history.

## Where settings live

Layers, later wins (architecture §12.3):

1. built-in defaults (`rexomp config show --origin` lists every key);
2. `~/.config/rexomp/config.toml` (`$XDG_CONFIG_HOME`), shared with rexomp 0.x, whose own settings are kept and ignored;
3. its `[projects."<root path>"]` table;
4. `~/.config/rexomp/projects/<project>/config.toml`;
5. `REXOMP_<SECTION>__<KEY>` environment variables.

Nothing is read from the repository: rexomp 0.x's `.rexomp.toml` is ignored. Project scripts (`init.sh`, `init-cleanup.sh`, `deploy.sh`) live in `~/.config/rexomp/projects/<project>/`.

## Commands

- `rexomp config show [--origin]`, `config check`, `config path`.
- `rexomp config set <key> <value> [--project]`, `config unset`, `config edit-history`, `config undo`.
- `rexomp project script show|set|rm|history|undo|test <name>`.

## Dashboard

`/rx-dashboard` edits `~/.config/rexomp/dashboard/dashboard.toml` (or `projects/<project>.toml`) over the built-in default; `rexomp dashboard schema` lists what a definition may hold.

## Plugins

Plugins live in `~/.config/rexomp/plugins/<name>/`. The built-ins `personas`, `scripts`, `usage` and `zed` are plugins too. `rexomp plugin list|info|enable|disable|logs|setup`; a plugin's commands are `rexomp <plugin> <command>` and `/rx-<plugin>-<command>`. See architecture §16.

## State

`~/.local/state/rexomp/<project>-<hash>/` (`$XDG_STATE_HOME`) holds the project's state and memory; `~/.local/share/rexomp/omp/` the omp package rexomp writes at launch.
