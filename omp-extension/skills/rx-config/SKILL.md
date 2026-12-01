---
name: rx-config
description: Read and change rexomp settings (name, language, models, worktree location, editor, timeouts, persona, plugins) and this project's init, init-cleanup and deploy scripts when the user asks. Any rexomp agent.
---
# rx-config

The user never edits rexomp's config or project scripts by hand; you do it for them through `rexomp`, from any role (master, worker, ask, setup). File tools cannot write rexomp's config dir, the repo or the memory. A small request ("use VS Code as the editor", "answer me in French") you handle yourself; a broader setup (first run, importing eclips, writing an init script) belongs in the `/rx-config` pane, which a master opens.

## Rules
- Change only what the user asked. Show the change first when it is more than one value (for a script, the full text or a `diff -u`), and apply it when they agree; a request that names the value is that agreement.
- Global by default (`~/.config/rexomp/config.toml`, shared with rexomp 0.x, whose tables are kept); `--project` for this project only (`~/.config/rexomp/projects/<project>/config.toml`). rexomp reads no config from the repo: never create a `.rexomp.toml` there (rexomp 0.x's file is ignored).
- Never write secrets: reference environment variables or files.
- Tell the user which file changed. New settings apply to agents and panes started afterwards; a running master keeps its prompt until it restarts.
- omp's own config (`~/.omp`, model roles) is never edited: print the exact YAML lines for the user to add under `modelRoles:` (roles `rexomp`, `rexomp-worker`, `rexomp-ask`, `rexomp-setup`, `rexomp-dashboard`), or set `models.<role>` to a model omp knows.

## Look
- `rexomp config show --origin`: the merged config and where each value comes from; `rexomp config check`; `rexomp config path`: the layers.
- `rexomp project script show [init|init-cleanup|deploy]`.
- `rexomp setup detect --json`: current values and scripts; eclips' `user_name`, `language` and scripts (`same_as_rexomp`); Zed `create_worktree` tasks; package manager files with their install command; untracked `.env*` files a new worktree lacks; omp model roles present or missing; the editor the Work pane opens (`editor.resolved`, or `editor.problem`).

## Change (each keeps the previous version)
- `rexomp config set <key> <value> [--project]`, `config unset <key> [--project]`. Keys: `user.name`, `user.language`, `models.master|worker|ask|setup|dashboard`, `spawn.branch_template`, `worktree.location` (`auto|sibling|zed`), `worktree.dir`, `editor.command`, `editor.name`, `inbox.on_open` (`hold|deliver`), `worker.respawn_note` (`silent|message`), `update.auto` (`true|false`: background self-update at launch), `worktree.tasks.zed_tasks|pinned`, `timeouts.<name>_ms`, `ui.*`, `plugins.*`. An invalid change is refused and nothing is written.
- `rexomp config add <key> --json '<object>' [--project]`, `config remove <key> --match <field>=<value>|--index <n> [--project]`: one entry of a list of tables, the only way to change one (`config set` refuses them). Key: `worktree.tasks.list`, the Work pane's tasks, fields `label`, `command`, `args` (list of strings), `cwd`; for example `config add worktree.tasks.list --json '{"label":"dev","command":"bun","args":["run","dev"]}'`. To change an entry, remove it, then add the new one.
- `rexomp config edit-history [--project]`, `config undo [--project]`.
- `rexomp project script set <name> [--from <file>]` (or the script on stdin), `project script rm|history|undo <name>`. Scripts get +x.

## Plugins
Plugins live in `~/.config/rexomp/plugins/<name>/` (a `plugin.toml` beside its files), never in the repository. The built-ins `personas`, `scripts`, `usage` and `zed` are plugins too; only enabled ones run, and a disabled one has no process, panel, command or hook.
- `rexomp plugin list [--json]`: every plugin, enabled or not, running in the core or not, and why one cannot load.
- `rexomp plugin info <name>`: its manifest, state and log file; `rexomp plugin logs <name> [--lines N]`.
- `rexomp plugin enable|disable <name>`: rewrites `plugins.enabled` in the global config, with history (`config undo` reverts it), and the core reloads its plugins.
- `rexomp plugin setup <name> <step>`: runs a step `setup detect` lists under `plugins.steps`.
- A plugin's own settings are `plugins.<name>.<key>` (`config set plugins.deploy-panel.script ~/bin/deploy-status`); its commands are `rexomp <name> <command>`, its omp commands `/rx-<name>-<command>`.
- `persona.name` picks a persona of the `personas` plugin (poirot, pistache, or `~/.config/rexomp/personas/<name>.md`): it changes the tone of chats only.

## Try (only when the user asks)
- `rexomp project script test init [--keep] [--timeout <s>]`: runs init.sh in a throwaway worktree of HEAD, streaming its output; removed afterwards unless `--keep`.
- `rexomp project script test deploy`: runs deploy.sh and checks its JSON against the deploy contract.

## Init script shape
Runs in each new worktree with `REXOMP_ROOT_PATH` (main checkout) and `REXOMP_WORKTREE_PATH`; eclips' `ECLIPS_ROOT_PATH`, `ECLIPS_WORKTREE_PATH` and `ECLIPS_SLUG` are set too. Exit 0 means ready.
```sh
#!/bin/sh
set -e
cd "$REXOMP_WORKTREE_PATH"
cp "$REXOMP_ROOT_PATH/.env" .env 2>/dev/null || true
npm ci
```

## eclips
eclips' settings are `user_name` and `language` in `~/.config/eclips/config`; its scripts are `~/.config/eclips/projects/<project>/{init,init-cleanup,deploy}.sh`. Bring them over with `config set user.name …`, `config set user.language …` and `project script set <name> --from <eclips script>`, after showing the diff.

Editor: rexomp runs `editor.command` directly, never through a shell, so a shell alias (`alias code=…` in `.zshrc`) or function is not seen. Check `setup detect`'s `editor`; when it reports a problem or the wrong program, set the absolute path, for example `rexomp config set editor.command /Applications/Zed.app/Contents/MacOS/cli` (find the target of an alias with `zsh -ic 'alias code'`). `editor.name` sets the button's label ("Zed", "VS Code", "Cursor") when the detected one is wrong.
