# Preview rendering

Status: stale (rexomp 0.x only, compatibility removed 2026-12-15).

Status in rexomp 1.0: 0.x only, replaced by the dashboard beside the master (`docs/architecture.md` §17, §18).

Decided: the `rexomp` binary renders the right-hand preview itself, as a terminal UI in one pane. It does not split the preview into one pane per source.

The preview is interactive, with the keyboard and the mouse: it selects worktrees and tickets and runs actions on them (open, create, remove a worktree; open a ticket, start work on it). Actions that can lose work, such as removing a worktree, ask for a confirmation first.

Selecting a row shows its actions as clickable buttons at the bottom of the panel, each with its key: a ticket can be opened in the browser or started as a worktree; a worktree can be opened in its tab or in the editor, its ticket and pull request opened when known, and it can be removed after a confirmation.

The selected row of the active panel is shown with a dark background tint (RGB 40,44,56) and bold text, keeping each span's own color; the inactive panel's selection is bold only.

Decided: the Worktrees panel lists the project's worktrees and the worktree tabs of the current session, one row each, grouped by state under headings ([`worktree-groups.md`](worktree-groups.md)). A row shows the branch name only, never a path; the main checkout is not listed. States: `working` (the tab's agent is running a turn), `waiting` (the agent is idle, waiting for the user), `finished` (the agent is idle and its last turn ran `rexomp report` or a `write` to `agent://`), `no tab` (the worktree has no open tab), `worktree removed` (the tab's worktree no longer exists; the row is greyed). The agent states come from the tab agent's omp session file; `no tab` and `worktree removed` come from the Rex tabs. After its branch name, a row shows how much its branch changed since it forked from the main branch, uncommitted changes included and untracked files left out, as `3 files +120 -45`, with `+N` in dim green, `-N` in dim red and the files count in dark gray; it is omitted when nothing changed. All of this is read on the preview's background refresh, never in the drawing loop.

Worktree rows keep their buttons. A `worktree removed` row offers Close tab and New worktree; Close tab closes the tab without confirmation, since no files are at risk. New worktree stays reachable when the list is empty.
