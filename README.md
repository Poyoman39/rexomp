<p align="center"><img src="assets/pistache.png" alt="Pistache, the Rexomp mascot" width="160"></p>

# Rexomp

Lightweight Rust workflow hub on top of Rex and omp: worktrees, quick tasks and Notion tickets.

## Install

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Poyoman39/rexomp/releases/latest/download/rexomp-installer.sh | sh
```

[Rex](https://www.superlogical.com/rex/docs) and [omp](https://github.com/can1357/oh-my-pi) must be installed.

Rexomp updates itself each time it starts.

## Usage

Run these inside a Rex terminal, from a git repository:

- `rexomp`: sets up the session, with the director (omp) on the left and the preview on the right.
- `rexomp preview`: your Notion tickets and the active worktrees, with the keyboard or the mouse. The selected row shows its actions as buttons: on a worktree, open its tab, open it in the editor, open its ticket or pull request, create a worktree, remove it (after a confirmation); on a ticket, open it in the browser or start a worktree for it. `q` quits.
- `rexomp worktree new <branch> [--task "<text>"] [--ticket <url>] [--prepare]`: creates the worktree where Zed would (`../worktrees/<project>/<branch>/<project>`, or Zed's `git.worktree_directory` setting) on a new branch and opens it in a new tab running omp; `--task` becomes that omp's first message, and both are stored on the branch. The main tab is named `★ <project>`; a worktree tab shows the branch type as a tag (`feat/login` → `[feat] login`, for `feat`, `fix`, `perf`, `refactor` and `chore`) and any other branch as `· <branch>`.
- `rexomp report <message>`: types a message into the director pane.
- `rexomp setup`: an agent sets up Notion and writes the config file (see [Notion setup](#notion-setup)).
- `rexomp status`: the `Work` pane on the right of each worktree tab: the task, the agent's todo list, the commits since the base branch, the uncommitted changes and the pull request, with buttons to open the editor, a file, the ticket or the PR.

The editor is `zed` unless the config says otherwise: `[editor] command = "code"`.

Buttons come in two styles, with Nerd Font icons unless `icons = false` (then the key letter replaces the icon): see `[ui]` in the [settings reference](#settings-reference).

Inside Rexomp's omp sessions (director, work tabs, setup), `/rexomp:new-worktree <task>` proposes a branch name, asks you to confirm it and starts the work in a new tab, and the `rexomp` skill lists these commands. They come from a plugin directory Rexomp writes to `~/.local/share/rexomp/omp-plugin` and passes with `--plugin-dir`; a plain `omp` does not see them.

Settings live in a TOML file. The first one found wins: `./.rexomp.toml`, then `.rexomp.toml` at the git root, then `~/.config/rexomp/config.toml` (`$XDG_CONFIG_HOME/rexomp/config.toml` if set). `REXOMP_NOTION_TOKEN` in the environment overrides `notion.token`. When none exists, `rexomp` offers to create one.

Each `[[notion.sources]]` is a database id and the `filter` of a [database query](https://developers.notion.com/reference/post-database-query), written in TOML with property names:

```toml
[notion]
token = "ntn_xxxxxxxxxxxx"

[[notion.sources]]
database = "0123456789abcdef0123456789abcdef"
filter = { and = [
  { property = "Dev", people = { contains = "<user id>" } },
  { property = "Lifecycle", select = { equals = "Ongoing" } },
] }

[[notion.sources]]
database = "fedcba9876543210fedcba9876543210"
filter = { property = "Assignee", people = { contains = "<user id>" } }
```

Worktree init (opt-in): Rexomp runs the tasks of a Zed `tasks.json` that have the `create_worktree` hook, one after another, in an `Init` pane of the new tab. The pane closes when they succeed and stays open on a failure. Enable it with a path relative to the main worktree:

```toml
[worktree.init]
zed_tasks = ".zed/tasks.json"
```

Per-project settings: a `[projects."<folder>"]` entry applies to the repository whose main worktree is that folder, and to all its worktrees. Its `notion`, `worktree`, `editor` or `persona` table replaces the top-level one of the same name, and an empty table turns it off:

```toml
[projects."~/code/rexomp"]
notion = {}

[projects."~/code/other"]
worktree = { init = { zed_tasks = ".zed/tasks.json" } }
```

## Worktree tasks

The `Work` pane lists the project's tasks: `Enter` or a click runs the selected one, `/` filters them, and pinned tasks get buttons with keys `1`–`9`. A task runs in its own pane in the tab's right column, from a shell so a server can be stopped with Ctrl-C and started again; `hide = "on_success"` runs it as the pane's program and closes the pane when it succeeds. Tasks use Zed's fields (`label`, `command`, `args`, `cwd`, `env`, `allow_concurrent_runs`, `reveal`, `hide`) and see `ZED_MAIN_GIT_WORKTREE`/`ZED_WORKTREE_ROOT` (also `REXOMP_MAIN_WORKTREE`/`REXOMP_WORKTREE_ROOT`). Tasks with the `create_worktree` hook are not listed: they are the worktree init.

```toml
[worktree.tasks]
zed_tasks = ".zed/tasks.json"
pinned = ["run:lemapp:dekit", "check:ts"]

[[worktree.tasks.list]]
label = "run:lemapp:dekit"
command = "$ZED_WORKTREE_ROOT/lemapp/bin/run"
args = ["--dekit", "--no-cron", "--no-worker"]
cwd = "$ZED_WORKTREE_ROOT"
```

`zed_tasks` imports a Zed tasks file (relative to the main worktree); a task in `list` replaces an imported one with the same label.

## Ticket workflow

Optional, per Notion source: what to change on a ticket when work starts and when it finishes. Every write asks for a confirmation first: `[y/N]` in a terminal; without one (an agent), the command prints the change, refuses and exits 1 until it is rerun with `--yes`, which agents pass only after asking you.

```toml
[[notion.sources.workflow]]
title_contains = "intercom#"
on_start = { set = { Lifecycle = { select = { name = "🔨 Ongoing" } } } }

[notion.sources.workflow.on_finish]
require = ["Reason", "Root Cause"]
guide = "How to word the values."
comment_unless = ["⏳ Fixed next deploy"]
set_by = { property = "Reason", values = { "🔧 code bug" = { Lifecycle = { select = { name = "⏳ Fixed next deploy" } } } } }
```

- `on_start.set` is applied when a worktree starts from that ticket (preview `Start work`, `worktree new --ticket`).
- `rexomp ticket finish` refuses while a `require`d property is empty, then applies `on_finish.set` and the `set_by` entry matching the current value of its property.
- `rexomp ticket show`, `ticket set <property> <json>` and `ticket comment <text>` read and write the worktree's ticket; `/rexomp:finish` lets the agent draft the required values, confirm them with you and write them.
- Values are Notion API property values. Writes need the integration's "Update content" capability, comments "Insert comments".

## Assistant

Optional: the preview watches for new work and hands it to the director.

```toml
[assistant]
notion = {}                                       # new tickets of the [notion] sources
slack = { token = "xoxp-…", user = "U…" }         # messages that mention you
```

- **Watches:** new Notion tickets and Slack mentions (user token with the `search:read` scope; `rexomp setup slack` lets an agent create it), at the intervals of the [settings reference](#settings-reference). Items already there when a source is enabled are not reported.
- **Does by itself:** types each new item into the director pane, which starts a prepared worktree (tab `⚗ [fix] <name>`) for a ticket or a bug report, or summarizes other Slack messages. The prepared tab's agent investigates, writes the fix and runs the checks, then reports "fix ready for review".
- **Never does:** commit, push, open a pull request, write to Notion or reply on Slack. A prepared worktree applies no ticket workflow; you review and take it from there.

## Screensaver

After a while without a key or a mouse move (`[screensaver] idle_minutes`, see the [settings reference](#settings-reference)), the preview and the `Work` pane dim, and Pistache walks in: every letter it touches falls and piles up at the bottom, then it curls up on the pile and sleeps, waking now and then to nibble a letter. It is only visual: any key or mouse move brings the screen back untouched (that input does nothing else), and the data keeps refreshing underneath.

## Personas

Optional: the omp agents Rexomp starts can talk in character. Only the tone of their chat replies changes; code, commits and files stay neutral.

- `poirot`: Hercode Poirot, a pun detective with an exaggerated Belgian accent.
- `pistache`: Pistache, Rexomp's Branchiosaurus Rex mascot, an enthusiastic baby dinosaur.

```toml
[persona]
name = "pistache"
```

## Notion setup

Run `rexomp setup`: an agent asks for the link of the Notion page where you see your issues, reads its views, turns the ones you pick into sources, creates the token and writes `~/.config/rexomp/config.toml`, asking before anything it does in Notion. It can reuse the token and user id of an old `~/.rexomp`.

### Manual setup

Choosing `[m]anual` on first start asks for the token, then lists your people, databases and people properties so you pick each by number; each source filters on you in the chosen property. It writes `~/.config/rexomp/config.toml` and never overwrites an existing one. To set the values by hand:

1. Token: create an internal integration at [notion.so/profile/integrations](https://www.notion.so/profile/integrations) ([guide](https://developers.notion.com/docs/create-a-notion-integration)) and copy its secret. Connect it to each database: `…` menu → Connections. A dashboard usually shows linked views: connect the **source** database (`…` → Source on the view).
2. Database id: open the database as a full page and copy the 32-character id from its URL, `notion.so/<workspace>/<DATABASE_ID>?v=…`.
3. Your user id, for people filters: copy the `id` of your entry below ([reference](https://developers.notion.com/reference/get-users)). If it is refused, enable "Read user information" in the integration's Capabilities.
   ```sh
   curl -s https://api.notion.com/v1/users -H "Authorization: Bearer $REXOMP_NOTION_TOKEN" -H "Notion-Version: 2022-06-28"
   ```
4. Filter: write it with the database's property names ([filter reference](https://developers.notion.com/reference/post-database-query-filter)).

## Settings reference

Tunable values, with their defaults. Each table can also go in a `[projects."<folder>"]` entry, where it replaces the top-level table.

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
| `worktree.init_pane_percent` | `50` | Height of the `Init` pane |
| `assistant.max_prepared` | `2` | Prepared worktrees alive at once |
| `assistant.notion_seconds` | `5` | Notion poll interval |
| `assistant.slack_seconds` | `60` | Slack poll interval |
| `screensaver.idle_minutes` | `10` | Idle time before the screensaver (`0` = off) |
| `ui.button_style` | `"two-tone"` | Button style, or `"outline"` |
| `ui.icons` | `true` | Nerd Font icons on buttons and Work sections |

## Releasing

Releases are built on a maintainer's Mac, not on CI. You need Rust with the targets `x86_64-apple-darwin`, `aarch64-unknown-linux-gnu` and `x86_64-unknown-linux-gnu` (`rustup target add …`), `dist`, `zig` and `cargo-zigbuild` for the Linux builds, Docker (for example Colima) to try the Linux binaries, and `gh` logged in.

1. Bump `version` in `Cargo.toml`, run `cargo build`, commit `Release X.Y.Z` and push to `main`.
2. Write the release notes to a file, starting with `## What's new in X.Y.Z`.
3. Run `scripts/release.sh X.Y.Z --notes-file <file>`. It checks the tree, runs clippy, builds the four targets, the installer and the manifest, tags `vX.Y.Z`, creates the GitHub release with every artifact and checks the installer URL.

## License

LGPL v3: see [COPYING.LESSER](COPYING.LESSER) and [COPYING](COPYING).
