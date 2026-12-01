# Configuration

## Commands

Run these inside a Rex terminal, from a git repository:

- `rexomp`: sets up the session, with the director (omp) on the left and the preview on the right.
- `rexomp preview`: your Notion tickets and the active worktrees, with the keyboard or the mouse. The selected row shows its actions as buttons: on a worktree, open its tab, open it in the editor, open its ticket or pull request, create a worktree, remove it (after a confirmation); on a ticket, open it in the browser or start a worktree for it. `q` quits.
- `rexomp worktree new <branch> [--task "<text>"] [--ticket <url>] [--prepare]`: creates a worktree and opens it in a new tab running omp (see [Worktrees](worktrees.md)).
- `rexomp status`: the `Work` pane of a worktree tab (see [Worktrees](worktrees.md#the-work-pane)).
- `rexomp report`: prints the director's omp agent address (`agent://<pid>`), where work tabs send their reports.
- `rexomp setup` / `rexomp setup slack`: an agent sets up Notion or Slack and writes the config (see [Notion](notion.md) and [Assistant](assistant.md)).
- `rexomp ticket show|set|comment|finish`: read and update the worktree's ticket (see [Notion](notion.md#ticket-workflow)).
- `rexomp doctor`, `rexomp repair`, `rexomp clean`: check a session, set the director up again in this pane, and remove links to worktree tabs closed outside Rexomp. `rexomp` itself repairs what it safely can when it starts, and says what happened and why.

Rexomp updates itself each time it starts. `rexomp update` (or `rexomp upgrade`) updates now and shows what's new; if the install can't update itself in place (no install receipt, or one for another install), it explains why and offers to run the official installer again.

## Keyboard

`Tab` / `Shift+Tab` move between lists and button rows, `↑↓` (or `j`/`k`) move in a list, `←→` (or `h`/`l`) pick a button, and `Enter` or `Space` presses it. Each button's letter works as a shortcut from anywhere. The footer shows the keys of the focused zone.

To change Rexomp settings, use the rexomp-config skill.

## The config file


Settings live in a TOML file. The first one found wins: `./.rexomp.toml`, then `.rexomp.toml` at the git root, then `~/.config/rexomp/config.toml` (`$XDG_CONFIG_HOME/rexomp/config.toml` if set). `REXOMP_NOTION_TOKEN` in the environment overrides `notion.token`. When none exists, `rexomp` offers to create one.

The editor is `zed` unless the config says otherwise:

```toml
[editor]
command = "code"
```

The editor button shows the command's name, so `subl` gives "Open in Subl", and `code` gives "Open in VS Code" with the VS Code icon.

## Command prompts

`[prompts]` appends extra instructions to Rexomp's omp commands, keyed by command name (`finish`, `new-worktree`). Each text is added after the command's own text and may use `{{rexomp}}` for the path of the Rexomp executable:

```toml
[prompts]
finish = '''
Before reporting, run the project's tests and fix any failure.
'''
```

## Quick task templates

`[[templates]]` adds a button to the preview's Worktrees panel, with keys `1` to `9` for the first nine. Pressing it creates a worktree named after the `label` and gives its agent the `task`:

```toml
[[templates]]
label = "Bump deps"
task = "Update all dependencies and fix the build"
```

## Per-project settings

A `[projects."<folder>"]` entry applies to the repository whose main worktree is that folder, and to all its worktrees. Each table in it (`notion`, `worktree`, `editor`, `persona`, `assistant`, `ui`, `screensaver`, `preview`, `work`, `prompts`, `templates`) replaces the top-level table of the same name, and an empty table (or `templates = []`) turns it off:

```toml
[projects."~/code/my-app"]
notion = {}

[projects."~/code/other"]
worktree = { init = { zed_tasks = ".zed/tasks.json" } }
work = { max_commits = 0 }
```

## Settings reference

Tunable values, with their defaults.

| Key | Default | Meaning |
|---|---|---|
| `preview.refresh_seconds` | `5` | How often the preview reloads tickets and worktrees |
| `preview.pr_cache_seconds` | `30` | How long a worktree's PR and ticket are cached |
| `preview.width_percent` | `40` | Width of the preview pane in the main tab |
| `preview.slug_max_length` | `40` | Longest branch name proposed from a ticket title |
| `work.refresh_seconds` | `2` | How often the `Work` pane reloads |
| `work.pr_cache_seconds` | `30` | How long the `Work` pane caches the PR |
| `work.width_percent` | `40` | Width of the `Work` pane in a worktree tab |
| `work.max_commits` | `3` | Commits listed under Done (`0` = all) |
| `work.task_pane_percent` | `50` | Height of a task pane |
| `work.subagent_pane_percent` | `30` | Size of a subagent pane |
| `worktree.init_pane_percent` | `50` | Height of the `Init` pane |
| `assistant.max_prepared` | `2` | Prepared worktrees alive at once |
| `assistant.stuck_minutes` | `5` | Minutes a prepared worktree's agent waits without reporting before the director is told |
| `assistant.notion_seconds` | `5` | Notion poll interval |
| `assistant.slack_seconds` | `60` | Slack poll interval |
| `screensaver.idle_minutes` | `10` | Idle time before the screensaver (`0` = off) |
| `ui.button_style` | `"two-tone"` | Button design: `"top-icon"`, `"outline"`, `"pill"`, `"notch"` or `"two-tone"`; `rexomp-next dashboard demo buttons` shows them all. Applies live; an unknown name warns and uses `"two-tone"` |
| `ui.icons` | `true` | Nerd Font icons on buttons and Work sections; `false` shows the key letter instead |
| `ui.main_tab_prefix` | `""` | Text put before the project name in the main tab's name |

## Screensaver

After `screensaver.idle_minutes` without a key or a mouse move, the preview and the `Work` pane dim, and Pistache walks in: every letter it touches falls and piles up at the bottom, then it curls up on the pile and sleeps, waking now and then to nibble a letter. It is only visual: any key or mouse move brings the screen back untouched (that input does nothing else), and the data keeps refreshing underneath.
