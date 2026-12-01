# Startup

What `rexomp` does when the user launches it inside a Rex terminal.

1. Takes over the current Rex session (the one holding `$REX_BLOCK`); it does not create a new one.
2. Renames that session `<project> - rexomp`, where `<project>` is the name of the folder of the main git worktree. Example: launched in `~/code/my-app`, the session becomes `my-app - rexomp`.
3. Sets up the layout of the current tab:
   - **Left: the director, always full height.** Any other pane of the main tab opens to its right, never below the director. The preview shares the right side with the panes below it; subagent panes stack in their own narrow column at the tab's right edge. An omp agent that never codes. It waits for the user's commands to manage worktrees and tasks, opens one tab per worktree in the current session, and receives the reports those tabs send back when they finish.
   - **Right: the preview.** An interactive overview of the issues assigned to the user (Issues panel, fed by Notion and/or GitHub per project) and of the active git worktrees, with actions on them.

```
┌────────────────────────┬──────────────────────┐
│ Director (omp)         │ Issues               │
│ waits for commands     ├──────────────────────┤
│ receives reports       │ Active worktrees     │
└────────────────────────┴──────────────────────┘
```
