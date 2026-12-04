# Work summary in worktree tabs

Decided for rexomp 1.0: each rexompTab has a Work pane (`ui.work_band`) with the Task, Progress (the agent's todo), Screenshots, Done (commits), In progress (uncommitted files) and Tasks sections, and the buttons Open in <editor> (`e`, `editor.command`), Open PR or Create PR (`p`), Address review (`r`), Rebase (`b`), Reinit (`i`), Wrap (`w`) and Delete (`d`). A parent's Work pane adds a children panel, and a child's shows its parent ([`child-tabs.md`](child-tabs.md)). Selecting a changed file opens it in the editor. Its git data refreshes every 10 s, the todo every 2 s and the PR every 60 s; the parts read from the state also refresh when the state changes.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: every worktree tab shows a live, read-only summary of the work in a `Work` pane on the right of the tab's agent: the task given when the worktree was created (kept in `git config branch.<branch>.description`), the latest todo list of the tab's agent (read from its omp session file), the commits made since the branch forked with their diff totals, and the uncommitted changes grouped as in `git status`, under a branch line with the upstream ahead/behind counts. It refreshes every 2 seconds. The main tab does not get one.

The summary is interactive: a button and the `e` key open the editor on the worktree, and selecting an uncommitted file opens it. The editor is `[editor] command` in the config, `zed` by default. The button is labelled with the editor's name taken from the command (`zed` gives "Open in Zed"); `code` gives "Open in VS Code" with the VS Code icon. This is how a task is handed over to the editor when it grows.
When the worktree was started from a ticket, its URL is kept in `git config branch.<branch>.rexomp-ticket`, and a button and the `t` key open it.
When the branch has a GitHub pull request, the branch line shows its number, state, review and checks (from `gh`, every 30 seconds), and a button and the `p` key open it.
