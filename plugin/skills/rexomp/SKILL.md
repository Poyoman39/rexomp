---
name: rexomp
description: Rexomp commands for this Rex session - start work in a worktree tab, report to the director, set up Notion, show the preview.
---
# Rexomp

Rexomp is a workflow hub on top of Rex and omp. Its main tab holds a director agent and a preview of issues and git worktrees; each piece of work runs in its own worktree tab.

## Commands

- `{{rexomp}} worktree new <branch> [--task "<text>"] [--ticket <url>] [--prepare]`: create a git worktree on the branch (new from main if it doesn't exist locally or on origin) and open it in a new tab running omp; `--task` becomes that omp's first message and both are stored on the branch. `--prepare` marks it as prepared by the assistant (tab `⚗ [fix] <name>`): no Notion write, and its agent never commits, pushes or replies.
- `{{rexomp}} report`: print the director's `agent://<pid>` address; when a work tab finishes its task, send the final report `<branch>: <summary>` to it with `write agent://<pid>`.
- `{{rexomp}} setup` / `{{rexomp}} setup slack`: let an agent set up Notion or Slack and write the Rexomp config.
- `{{rexomp}} preview`: show the issues and the worktrees.
- `{{rexomp}} status`: the Work pane of a worktree tab: task, todo progress, commits, uncommitted changes, PR.
- `{{rexomp}} ticket show`: the worktree's Notion ticket and its finish workflow, as JSON.
- `{{rexomp}} ticket set "<property>" '<JSON value>'`, `{{rexomp}} ticket finish`, `{{rexomp}} ticket comment "<text>"`: write to that ticket. `/rexomp:finish` can walk through them when the project's extra prompt asks it to.
- `{{rexomp}} project start`: run the project's `run` command in a `Project` pane of the worktree tab (focus it if already there), wait for its port, print the url.
- `{{rexomp}} project open`: print the project's url.

## Rules

- The director never writes code. It starts every piece of work with `/rexomp:new-worktree` or `{{rexomp}} worktree new`.
- Notion writes (`ticket set`, `ticket finish`, `ticket comment`, `worktree new --ticket`) need the user's explicit yes: ask with the `ask` tool, showing exactly what will be written, then pass `--yes`. Without `--yes` they refuse and exit 1.
- Before the final report of a visible change, start the project, open it in your own browser tab and attach screenshots.

To change Rexomp settings, use the rexomp-config skill.
