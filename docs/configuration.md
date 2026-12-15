# Configuration

You never edit rexomp's files by hand: ask any rexomp agent, or open `/rx-config`, and it changes them with `rexomp config set|unset|add|remove|undo`, `rexomp plugin enable|disable` and `rexomp project script set`, validated and with history.

## Where settings live

Layers, later wins (architecture §12.3):

1. built-in defaults (`rexomp config show --origin` prints every key that has a value, with its layer);
2. the repo's `.rexomp/config.toml`, the project's shared default, committed like code;
3. `~/.config/rexomp/config.toml` (`$XDG_CONFIG_HOME`);
4. its `[projects."<root path>"]` table;
5. `~/.config/rexomp/projects/<project>/config.toml`;
6. `REXOMP_<SECTION>__<KEY>` environment variables.

Project scripts (`init.sh`, `init-cleanup.sh`, `deploy.sh`) live in `~/.config/rexomp/projects/<project>/`, or in the repo's `.rexomp/`, which mirrors that dir. A user script, when present, wins over the repo one. `rexomp config` and `rexomp project script` write only your files, never `.rexomp/`. rexomp 0.x's `.rexomp.toml` is ignored.

## Trusting repo scripts

Repo scripts never run until you run `rexomp trust` in a terminal in the project: it shows each script and asks `Trust these scripts? [y/N]`. It is asked again whenever a repo script changes, and it refuses without a terminal, so an agent cannot trust for you. Until then, spawning a rexompTab refuses when its init or init-cleanup script comes from the repo, and the deploy panel does not run the repo's `deploy.sh`. A cloned repo cannot make rexomp run code without your trust; its `config.toml` always applies.

## Commands

- `rexomp config show [--origin]`, `config check`, `config path`.
- `rexomp config set <key> <value> [--project]`, `config unset`, `config edit-history`, `config undo`.
- `rexomp config add <key> --json '<object>'` and `config remove <key> --match <field>=<value>|--index <n>` change one entry of a list of tables, such as `worktree.tasks.list`.
- `rexomp project script show|set|rm|history|undo|test <name>`.

## Updates

Rexomp updates itself in the background at launch. `update.auto = false`, or `REXOMP_NO_UPDATE=1` in the environment, turns that off; see [Updates](updates.md).

## Delivery

`wrap.delivery` tells rexompTabs how work lands: `pr` (default) commits, pushes and opens a pull request, and the tab wraps once it is merged; `trunk` rebases on `origin/main`, merges the branch into `main` with `--no-ff`, pushes, then wraps. `wrap.instructions` adds free text to that rule. Both follow the layers above; set them for one project with `rexomp config set wrap.delivery trunk --project`. A brief that says otherwise wins.

## Ask agent

`ask.enabled = true` enables `/rx-ask` and `rexomp ask`: an ask agent in its own tab, opened only on demand, and the Ask button of the `actions` template. Off by default.

## Dashboard

`/rx-dashboard` edits `~/.config/rexomp/dashboard/dashboard.toml` (or `projects/<project>.toml`) over the built-in default; `rexomp dashboard schema` lists what a definition may hold.

## Triggers

Triggers act on new events on their own; none runs until you add one. Ask any rexomp agent ("tell me when someone comments on my PRs", "open a rexompTab for each new review on my PRs"), and it writes `~/.config/rexomp/triggers/<id>.toml` (or `projects/<project>/<id>.toml` for one project) with `rexomp trigger set`. Sources: `builtin:github.pr_review` (new reviews and comments on your open PRs), `builtin:github.pr_status` (one of your open PRs is ready, all checks passed and review approved, or its checks failed; `notify` only: the master asks you whether the PR's rexompTab should merge it or fix it), `builtin:notion.assigned` (new tickets in the Issues plugin's Notion sources) and `builtin:command` (runs `command` with `sh -c` in the main checkout and fires when its exit code or output changes). `rexomp trigger set <id> --temp` makes a temporary trigger for the project, removed at the next master start; the Triggers panel's `+` after the title (or `c`) asks the setup agent for one. `action = "notify"` makes the master tell you and propose what to do; `action = "spawn"` makes rexomp open a rexompTab right away from the trigger's brief template, without going through the master. The first poll only records what already exists, so enabling a trigger never floods the inbox. `rexomp trigger list` shows each trigger's last run, last error and seen count. See architecture §16.9.

## Plugins

Plugins live in `~/.config/rexomp/plugins/<name>/`. The built-ins `issues` (the Issues panel: your Notion tickets, the repo's GitHub issues and the PRs awaiting your review), `personas`, `scripts`, `usage` and `zed` are plugins too. `rexomp plugin list|info|enable|disable|logs|setup`; a plugin's commands are `rexomp <plugin> <command>` and `/rx-<plugin>-<command>`. See architecture §16.

## State

`~/.local/state/rexomp/<project>-<hash>/` (`$XDG_STATE_HOME`) holds the project's state, and its memory in `memory/`; `~/.local/share/rexomp/omp/` the omp package rexomp writes at launch.
