# Rexomp docs

- [Configuration](configuration.md): the config file, per-project settings and every setting with its default.
- [Notion](notion.md): connect Notion, ticket sources and the ticket workflow.
- [Worktrees](worktrees.md): where worktrees go, their tabs, worktree init, tasks and the `Work` pane.
- [Assistant](assistant.md): watching Notion and Slack, prepared worktrees, Slack setup.
- [omp integration](omp.md): the director and work-tab agents, the plugin command and skill, personas.
- [Releasing](releasing.md): for maintainers.
- [Architecture](architecture.md): for contributors, the target architecture, built in `crates/` as a separate `rexomp-next` binary, not released, until it replaces `rexomp`. To test a branch before merging, `scripts/install-next.sh` installs it from the checkout as `~/.local/bin/rexomp-next` without touching an installed `rexomp`; `--uninstall` removes it.

Back to the [README](../README.md).
