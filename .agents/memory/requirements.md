# Requirements

- Lightweight: a native binary, no Electron-like app.
- Does not replace the text editor; hands the work over to it when a task grows.
- Takes and handles small tasks fast, without opening the editor.
- Watches the issues assigned to the user (Notion tickets and/or GitHub issues, per project) and handles them quickly.
- Lists every active worktree and creates new ones on demand, without blocking the user.
- Uses Rex sessions, tabs and panes: a main tab opens one tab per worktree or task.
- Installs with one command: a `curl … | sh` line shown at the top of the README.
- Updates itself automatically, without the user running the install again.
- Shows each subagent in its own pane of the tab that started it, so the user can follow its progress live. This covers every rexomp tab, the director tab included, and both task subagents and `/vibe` worker sessions. The pane's title shows whether the subagent is working or idle (for example `reviewer · ● working`), and closes when the subagent ends.
