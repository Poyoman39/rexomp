# Project run

Status: stale (rexomp 0.x only, compatibility removed 2026-12-15).

Status in rexomp 1.0: 0.x only. `run` is ignored with a note and `rexomp project start|open` is gone: the project's `init` script starts the project beside each rexompTab, and `rexomp init-wait` waits for it. Dev-server port allocation is deferred (OQ-13).

Decided: a `run` table (top level or per project) tells rexomp how to start the project: `command` and `url`, both with a `{port}` placeholder. `rexomp project start` runs the command in a dedicated `Project` pane of the worktree tab (focusing it if it is already there), waits for the port and prints the url; `rexomp project open` prints the url.

The port is chosen once per branch, the first free one of 8000, 8010, 8020…, and stored as the branch config `rexomp-port`, so it stays stable across restarts.

When the project has `run`, worktree agents are told to start it, open it and attach screenshots to their final report.

```toml
[projects."/path/to/project".run]
command = "bin/run -p {port}"
url = "http://localhost:{port}"
```
