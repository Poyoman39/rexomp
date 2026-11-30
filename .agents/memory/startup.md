# Startup

What `rexomp` does when the user launches it inside a Rex terminal.

1. Takes over the current Rex session (the one holding `$REX_BLOCK`); it does not create a new one.
2. Renames that session `<project> - rexomp`, where `<project>` is the name of the folder of the main git worktree. Example: launched in `~/code/my-app`, the session becomes `my-app - rexomp`.
3. Sets up the layout of the current tab:
   - **Left: the director, always full height.** Any other pane of the main tab opens in the right column, never below the director. The right column holds every other pane (the preview, subagent panes) and they share its space between them. An omp agent that never codes. It waits for the user's commands to manage worktrees and tasks, opens one tab per worktree in the current session, and receives the reports those tabs send back when they finish.
   - **Right: the preview.** An interactive overview of the Notion tickets assigned to the user and of the active git worktrees, with actions on them.

```
┌────────────────────────┬──────────────────────┐
│ Director (omp)         │ Notion tickets       │
│ waits for commands     ├──────────────────────┤
│ receives reports       │ Active worktrees     │
└────────────────────────┴──────────────────────┘
```
