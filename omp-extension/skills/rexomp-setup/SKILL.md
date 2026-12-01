---
name: rexomp-setup
description: Use when setting up or changing rexomp's configuration or this project's init, init-cleanup or deploy scripts (rexomp setup agent).
---
# rexomp setup

Every change goes through `rexomp-next`; file tools cannot write rexomp's config dir, the repo or the memory.

## Look
- `rexomp-next setup detect --json`: current user name and language, config files, this project's scripts; eclips' `user_name`, `language` and scripts (with `same_as_rexomp`); Zed `create_worktree` tasks; package manager files with their install command; untracked `.env*` files a new worktree lacks; omp model roles present or missing.
- `rexomp-next config show --origin`: the merged config and where each value comes from. `rexomp-next config check`: errors and warnings.
- `rexomp-next project script show [init|init-cleanup|deploy]`.

## Change (each keeps the previous version)
- `rexomp-next config set <key> <value> [--project]`, `config unset <key> [--project]`: keys like `user.name`, `user.language`, `models.master|worker|ask|setup`, `spawn.branch_template`, `worktree.location` (`auto|sibling|zed`), `worktree.dir`, `editor.command`, `timeouts.<name>_ms`. `--project` writes this project's file instead of the global one. An invalid change is refused and nothing is written.
- `rexomp-next config edit-history [--project]`, `config undo [--project]`.
- `rexomp-next project script set <name> [--from <file>]` (or the script on stdin), `project script rm|history|undo <name>`. Scripts get +x.

## Try (only when the user asks)
- `rexomp-next project script test init [--keep] [--timeout <s>]`: runs init.sh in a throwaway worktree of HEAD, streaming its output; removed afterwards unless `--keep`.
- `rexomp-next project script test deploy`: runs deploy.sh and checks its JSON against the deploy contract.

## Init script shape
```sh
#!/bin/sh
set -e
cd "$REXOMP_WORKTREE_PATH"
cp "$REXOMP_ROOT_PATH/.env" .env 2>/dev/null || true
npm ci
```

## eclips
eclips' settings are `user_name` and `language` in `~/.config/eclips/config`; its scripts are `~/.config/eclips/projects/<project>/{init,init-cleanup,deploy}.sh`. Bring them over with `config set user.name …`, `config set user.language …` and `project script set <name> --from <eclips script>`, after showing the diff (`diff -u`).
