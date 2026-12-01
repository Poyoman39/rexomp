# Worktrees

## Creating one

`rexomp worktree new <branch> [--task "<text>"] [--ticket <url>] [--prepare]`, the preview's `New worktree` button, or `/rexomp:new-worktree <task>` in an omp agent creates a git worktree on the branch (new from main if it doesn't exist locally or on origin) and opens it in a new Rex tab running omp. `--task` becomes that omp's first message, and the task and ticket are stored on the branch. `--prepare` is for the [assistant](assistant.md).

The worktree goes where Zed would put it: `../worktrees/<project>/<branch>/<project>` next to the main repository, or Zed's `git.worktree_directory` setting (from `.zed/settings.json`, then `~/.config/zed/settings.json`).

## Tabs

The main tab is named after the project, with its first letter capitalized (`lempire` → `Lempire`; `ui.main_tab_prefix` puts something in front, empty by default). A worktree tab shows the branch type as a tag: `feat/login` → `[feat] login`, for `feat`, `fix`, `perf`, `refactor` and `chore`; any other branch shows as `· <branch>`, and prepared worktrees get `⚗` in front. Rexomp remembers each branch's tab, so `Open tab` focuses it even after a rename.

## Worktree init

Opt-in: Rexomp runs the tasks of a Zed `tasks.json` that have the `create_worktree` hook, one after another, in an `Init` pane of the new tab. The pane closes when they succeed and stays open on a failure. Enable it with a path relative to the main worktree:

```toml
[worktree.init]
zed_tasks = ".zed/tasks.json"
```

## The Work pane

The `Work` pane (`rexomp status`) sits on the right of each worktree tab. It shows the task, the agent's todo list, the last commits since the base branch (`work.max_commits`), the uncommitted changes and the pull request, with buttons to open the editor, the ticket or the PR. `Enter` on a file opens it in the editor.

More buttons talk to the tab's `Agent` pane, or act on the worktree:

- `Rebase` (`b`), shown when the branch is behind main: asks the agent to rebase on main.
- `Finish` (`f`): sends `/rexomp:finish` to the agent.
- `Create PR` (`p`), shown instead of `Open PR` when the branch has no pull request: asks the agent to push the branch and open one with `gh pr create`.
- `Delete` (`d`): after a confirmation, removes the worktree, deletes its local branch (the remote branch stays) and closes the tab. It refuses when the worktree has uncommitted files or unpushed commits, or has no upstream and commits that are not on main.

## Tasks

The `Work` pane lists the project's tasks: `Enter` or a click runs the selected one, `/` filters them, and pinned tasks get buttons with keys `1`–`9`. A task runs in its own pane in the tab's right column, from a shell so a server can be stopped with Ctrl-C and started again; `hide = "on_success"` runs it as the pane's program and closes the pane when it succeeds. Tasks use Zed's fields (`label`, `command`, `args`, `cwd`, `env`, `allow_concurrent_runs`, `reveal`, `hide`) and see `ZED_MAIN_GIT_WORKTREE`/`ZED_WORKTREE_ROOT` (also `REXOMP_MAIN_WORKTREE`/`REXOMP_WORKTREE_ROOT`). Tasks with the `create_worktree` hook are not listed: they are the worktree init.

```toml
[worktree.tasks]
zed_tasks = ".zed/tasks.json"
pinned = ["dev", "test"]

[[worktree.tasks.list]]
label = "dev"
command = "npm"
args = ["run", "dev"]
cwd = "$ZED_WORKTREE_ROOT"
```

`zed_tasks` imports a Zed tasks file (relative to the main worktree); a task in `list` replaces an imported one with the same label.
