# Startup

What `rexomp` does when the user launches it (`docs/architecture.md` §5.4, [`relaunch-guard.md`](decisions/product/relaunch-guard.md)).

1. It always starts a master, even when another one is live for the project. Inside Rex, the current pane becomes the master: the session is renamed `<project> - rexomp`, the tab `Master: <project>`, the dashboard opens beside it as stacked Rex panes ([`dashboard-rex-panes.md`](decisions/product/dashboard-rex-panes.md)), and the master's omp starts a fresh session (`rexomp resume` resumes the latest master session no live process holds instead). When the master's omp exits, the panes opened beside it close and the pane is back at the shell with a `rexomp resume` hint. Outside Rex, it creates a Rex session for the project whose pane runs the master.
2. The first launch ever opens on defaults and shows one line offering `rexomp onboard`; onboarding is never forced.

The master is an omp agent that never codes: it starts rexompTabs with `/rx-spawn`, each in its own worktree and tab, keeps the project's memory, and gets their pings when they wrap.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

What `rexomp` does when the user launches it inside a Rex terminal.

1. Takes over the current Rex session (the one holding `$REX_BLOCK`); it does not create a new one.
2. Renames that session `<project> - rexomp`, where `<project>` is the name of the folder of the main git worktree. Example: launched in `~/code/my-app`, the session becomes `my-app - rexomp`.
3. Sets up the layout of the current tab:
   - **Left: the director, always full height.** Any other pane of the main tab opens to its right, never below the director. Subagent panes stack in their own narrow column right next to the director, left of the preview; the preview shares the rest of the right side with the panes below it. An omp agent that never codes. It waits for the user's commands to manage worktrees and tasks, opens one tab per worktree in the current session, and receives the reports those tabs send back when they finish.
   - **Right: the preview.** An interactive overview of the issues assigned to the user (Issues panel, fed by Notion and/or GitHub per project) and of the active git worktrees, with actions on them.

```
┌────────────────────────┬──────────────────────┐
│ Director (omp)         │ Issues               │
│ waits for commands     ├──────────────────────┤
│ receives reports       │ Active worktrees     │
└────────────────────────┴──────────────────────┘
```
