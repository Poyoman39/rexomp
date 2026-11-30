# omp integration

Rexomp starts [omp](https://github.com/can1357/oh-my-pi) agents: the **director** in the main tab, and one agent per worktree tab.

- **Director:** manages worktrees and tasks, never writes code itself. It starts work with `/rexomp:new-worktree <task>` or `rexomp worktree new`, reads the reports work tabs send it as omp agent messages, and handles the [assistant](assistant.md)'s `[assistant]` lines, which are still typed into its pane.
- **Work tabs:** each agent works in its worktree and, when done, runs `rexomp report` and sends `<branch>: <summary>` to the address it prints with `write agent://<pid>`. A prepared worktree's agent never commits, pushes or replies; it reports "fix ready for review".

## Plugin command and skill

Inside Rexomp's omp sessions (director, work tabs, setup), `/rexomp:new-worktree <task>` proposes a branch name, asks you to confirm it and starts the work in a new tab; `/rexomp:finish` finishes the worktree's work, follows the project's extra instructions if any (see [Configuration](configuration.md#command-prompts)) and reports to the director. The `rexomp` skill lists Rexomp's commands. They come from a plugin directory Rexomp writes to `~/.local/share/rexomp/omp-plugin` and passes with `--plugin-dir`; a plain `omp` does not see them.

## Personas

Optional: the agents can talk in character. Only the tone of their chat replies changes; code, commits and files stay neutral.

- `poirot`: Hercode Poirot, a pun detective with an exaggerated Belgian accent.
- `pistache`: Pistache, Rexomp's Branchiosaurus Rex mascot, an enthusiastic baby dinosaur with five cries.

```toml
[persona]
name = "pistache"
```
