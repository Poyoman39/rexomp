# Requirements

- Lightweight: a native binary, no Electron-like app.
- Does not replace the text editor; hands the work over to it when a task grows.
- Takes and handles small tasks fast, without opening the editor.
- Shows the issues assigned to the user and handles them quickly: the dashboard's `issues` template reads them from the built-in `issues` plugin (Notion sources, GitHub issues, review requests).
- Lists every active worktree and creates new ones on demand, without blocking the user.
- Uses Rex sessions, tabs and panes: a main tab opens one tab per worktree or task.
- Installs with one command: a `curl … | sh` line shown at the top of the README.
- Updates itself automatically, without the user running the install again.
- Shows each subagent in its own pane beside the agent that started it (the master or a rexompTab), so the user can follow it live; the pane closes when the subagent ends. Once the user defines subagents of their own, one panel lists them all instead ([`subagents-panel.md`](decisions/product/subagents-panel.md)).
- Lets an agent of any harness hand work to a subagent of any other harness and model, for users who define one; nothing changes for the others ([`mixed-subagents.md`](decisions/product/mixed-subagents.md)).
