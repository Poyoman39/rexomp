# Configuration

You never edit rexomp's files by hand: ask any rexomp agent, or open `/rx-config`, and it changes them with `rexomp config set|unset|add|remove|undo`, `rexomp plugin enable|disable` and `rexomp project script set`, validated and with history.

## Where settings live

Layers, later wins (architecture §12.3):

1. built-in defaults (`rexomp config show --origin` prints every key that has a value, with its layer);
2. the repo's `.rexomp/config.toml`, the project's shared default, committed like code;
3. `~/.config/rexomp/config.toml` (`$XDG_CONFIG_HOME`);
4. its `[projects."<root path>"]` table;
5. `~/.config/rexomp/projects/<project>/config.toml`;
6. `REXOMP_<SECTION>__<KEY>` environment variables.

Project scripts (`init.sh`, `init-cleanup.sh`, `deploy.sh`) live in `~/.config/rexomp/projects/<project>/`, or in the repo's `.rexomp/`, which mirrors that dir. A user script, when present, wins over the repo one. `rexomp config` and `rexomp project script` write only your files, never `.rexomp/`.

## Trusting repo scripts

Repo scripts never run until you run `rexomp trust` in a terminal in the project: it shows each script and asks `Trust these scripts? [y/N]`. It is asked again whenever a repo script changes, and it refuses without a terminal, so an agent cannot trust for you. Until then, spawning a rexompTab refuses when its init or init-cleanup script comes from the repo (except with `spawn.worktree = false`, which runs no init), and the deploy panel does not run the repo's `deploy.sh`. A cloned repo cannot make rexomp run code without your trust; its `config.toml` always applies.

## Commands

- `rexomp config show [--origin]`, `config check`, `config path`.
- `rexomp config set <key> <value> [--project]`, `config unset`, `config edit-history`, `config undo`.
- `rexomp config add <key> --json '<object>'` and `config remove <key> --match <field>=<value>|--index <n>` change one entry of a list of tables, such as `worktree.tasks.list`.
- `rexomp project script show|set|rm|history|undo|test <name>`.

## Updates

Rexomp updates itself in the background at launch. `update.auto = false`, or `REXOMP_NO_UPDATE=1` in the environment, turns that off; see [Updates](updates.md).

## Delivery

`wrap.delivery` tells rexompTabs how work lands: `pr` (default) commits, pushes and opens a pull request, and the tab wraps once it is merged; `trunk` rebases on `origin/main`, merges the branch into `main` with `--no-ff`, pushes, then wraps. `wrap.instructions` adds free text to that rule. Both follow the layers above; set them for one project with `rexomp config set wrap.delivery trunk --project`. A brief that says otherwise wins.

## Without worktrees

By default each rexompTab gets its own git worktree and branch, and delivers as `wrap.delivery` says. A project that does not want a branch and a PR per task sets `spawn.worktree` (default `true`) to `false`, usually for that project only: `rexomp config set spawn.worktree false --project`. A rexompTab spawned then has no worktree, no branch and no PR:

- **Spawn** only opens a Rex tab running the rexompTab agent in the project's main checkout. It creates no branch and runs no init: no Init pane, `rexomp reinit` refuses, and the ready worktree (`spawn.ready_worktree`) is neither taken nor prepared. `--branch` and `--base` are refused; child tabs (`--parent`) work.
- **Agent**: it edits the main checkout and never commits or pushes: git is yours. Several such tabs may run at once on the same checkout, with no lock; each is told it shares it. It wraps only when you ask: `/rx-wrap`, the Work pane's Wrap button, or telling it the work is done or cancelled. `wrap.delivery` does not apply to it; `wrap.instructions` still does.
- **Wrap** writes the summary, pings the master (or the parent tab) and closes the tab. It checks no PR, uncommitted or unpushed work, and removes no worktree or branch: the changes stay in the main checkout.
- **Work pane** keeps Task, Progress, Screenshots, In progress (the main checkout's `git status`, other tabs' changes included) and Tasks. It hides the branch header, Done, Create PR, Address review, Rebase, Review, the PR section and the PR emoji in the tab's name.
- `rexomp ls` shows `-` for its branch and PR and `(main checkout)` for its worktree; `rexomp review` refuses it.

Each tab records its mode when it is spawned: changing the setting affects only tabs spawned afterwards.

## Agents

omp is the default and the fully supported agent. rexomp also runs Claude Code (a recent version), OpenAI's Codex CLI (0.180.0 or later), or any other terminal agent command. When `agent.kind` is unset, rexomp picks omp or Claude Code, the first one installed, omp first. Codex and `command` are never picked automatically: set `agent.kind`.

```toml
[agent]
kind = "claude"            # "omp" | "claude" | "codex" | "command"

[agents.claude.models]     # Claude Code models per role: master, rexomp_tab, ask, setup, dashboard, trigger
master = "opus"
rexomp_tab = "sonnet"
[agents.claude.effort]     # low | medium | high | xhigh | max, per role
master = "high"

[agents.codex]
sandbox = "workspace-write" # "workspace-write" (default) | "danger-full-access"
[agents.codex.models]      # Codex models per role, same roles as above
master = "gpt-5.5"
[agents.codex.effort]      # none | minimal | low | medium | high | xhigh | max | ultra, per role (each model accepts some of them)
master = "high"

[agents.command]
argv = ["gemini"]          # the agent command to run
```

`[models]` stays omp's model roles. Each master and rexompTab remembers the agent it started with, so a respawn or `rexomp resume` keeps it even if the config changed.

With Claude Code, rexomp loads its own plugin for each session and never writes to `~/.claude`. Claude Code's own one-time prompts (trusting the workspace, the bypass-permissions warning the first time an ask, setup, dashboard or trigger agent starts) are yours to answer.

With Codex, rexomp passes its hooks, prompt and settings on the command line of each session and never writes your Codex config. It marks the folder it starts Codex in as trusted for that session, so Codex shows no trust dialog, and Codex never asks for approvals: the sandbox and rexomp's write guards are the limits. See [Codex](#codex).

With `command`, rexomp types its messages into the agent when it is idle and you are not typing.

| Feature | omp | Claude Code | Codex | Any command |
|---|---|---|---|---|
| Masters, rexompTabs, spawn, wrap, pings, memory | yes | yes | yes (a ping can take about 10 s to start; after you interrupt a turn, it waits for your next message) | yes |
| `/rx-*` commands | yes | yes | yes, typed `rx-<name>` | no (the agent is pointed to the command files to follow) |
| Session resume (respawn, `rexomp resume`) | yes | yes | yes | no (a respawn starts over from the brief) |
| Write guards (master, ask and trigger agents can't edit the main checkout; memory only through rexomp) | yes | yes | yes | no (the prompt asks, nothing enforces it) |
| Work pane todo | yes | yes | yes, when the agent keeps a plan | no |
| Model and token counts per tab | yes | yes | yes | no |
| Cost in dollars per tab | yes | no (tokens only) | no (tokens only) | no |
| Usage meters | yes | yes, through omp | yes, through omp | yes, through omp |
| Work pane screenshots | yes, from the agent's last report | yes, from its last reply that names images | yes, from its last reply that names images | no |
| Subagent panes | yes | yes | yes | no |
| Service panes | yes, for bash commands the agent names | yes, for every background Bash command | only when the agent runs the command with `rexomp term`, as its prompt asks | no |
| Warning when a turn of an ask or trigger agent changed the main checkout | yes | yes | yes, for setup and dashboard agents too | no |
| Plugin commands (`/rx-<plugin>-<command>`) | yes | yes | yes, typed `rx-<plugin>-<command>` | no |

With Claude Code, every command the agent runs in the background opens a service pane, so background builds and tests get one too, not only dev servers. Your Claude Code permission rules (allow, ask, deny) apply to the command as the agent wrote it, so they need no change. An ask or deny rule that matches the rewritten `rexomp term …` command applies too.

The usage meters come from `omp usage`, whichever agent runs in the tab: they need omp installed and signed in to the providers you want to see.

### Codex

`agent.kind = "codex"` runs `codex` from your `PATH`, else the one inside the ChatGPT app on macOS. rexomp refuses a version older than 0.180.0. Sign in once with `codex login`.

**Commands** are typed without the slash, as the first word of a message: `rx-spawn fix the login page`, `rx-wrap`. Codex rejects unknown slash commands, so `/rx-spawn` does not work there. `$rx-spawn …` works too, but `$rx-wrap` alone does not: `$` opens a Codex list that keeps Enter for itself.

**Pings after an interrupt**: when you interrupt a turn, Codex holds what is queued until your next message. The pings are kept and start right after it.

**Service panes** open only when the agent runs a server with `rexomp term`. Its prompt asks for it, but nothing forces it: Codex has no background option rexomp could detect.

**Sandbox.** `agents.codex.sandbox` chooses what the commands Codex runs may write:

- `workspace-write` (default): the temp dirs and rexomp's state, plus
  - for a rexompTab, its worktree and the parts of the repository's `.git` that commit, fetch, rebase and push need;
  - for the other agents (master, ask, setup, dashboard), rexomp's config; your checkout is read-only. A trigger agent working in a PR worktree gets both.

  The rest of the disk is read-only. Network access is on.
- `danger-full-access`: no sandbox, for every agent.

The default blocks:

- tools that write caches or files outside the worktree (package manager stores, build caches in your home). Point the tool's cache inside the worktree or the temp dir, or use `danger-full-access`;
- changes to the repository's git config and git hooks, which git would later run outside the sandbox. So `git push -u` cannot save the upstream: the agent uses `git push origin HEAD`;
- commits by a rexompTab without a worktree (`spawn.worktree = false`), which never commits anyway;
- `rexomp config set` from a rexompTab, and `rexomp project script test init` from the setup agent: ask the master for the first, run the second in a terminal.

The sandbox prevents accidents. It is not a security boundary: commands started with `rexomp term` or `rex` run outside it.

```sh
rexomp config set agents.codex.sandbox danger-full-access            # everywhere
rexomp config set agents.codex.sandbox danger-full-access --project  # this project only
```

The setting applies to agents started afterwards.

## Ask agent

`ask.enabled = true` enables `/rx-ask` and `rexomp ask`: an ask agent in its own tab, opened only on demand, and the Ask button of the `actions` template. Off by default.

## Dashboard

`/rx-dashboard` edits `~/.config/rexomp/dashboard/dashboard.toml` (or `projects/<project>.toml`) over the built-in default; `rexomp dashboard schema` lists what a definition may hold.

## Triggers

Triggers act on new events on their own; none runs until you add one. Ask any rexomp agent ("tell me when someone comments on my PRs", "open a rexompTab for each new review on my PRs"), and it writes `~/.config/rexomp/triggers/<id>.toml` (or `projects/<project>/<id>.toml` for one project) with `rexomp trigger set`. Sources: `builtin:github.pr_review` (new reviews and comments on your open PRs), `builtin:github.pr_status` (one of your open PRs is ready, all checks passed and review approved, or its checks failed; `notify` only: the master asks you whether the PR's rexompTab should merge it or fix it), `builtin:notion.assigned` (new tickets in the Issues plugin's Notion sources) and `builtin:command` (runs `command` with `sh -c` in the main checkout and fires when its exit code or output changes). `rexomp trigger set <id> --temp` makes a temporary trigger for the project, removed at the next master start; the Triggers panel's `+` after the title (or `c`) asks the setup agent for one. `action = "notify"` makes the master tell you and propose what to do; `action = "spawn"` makes rexomp open a rexompTab right away from the trigger's brief template, without going through the master. The first poll only records what already exists, so enabling a trigger never floods the inbox. `rexomp trigger list` shows each trigger's last run, last error and seen count. See architecture §16.9.

## Plugins

Plugins live in `~/.config/rexomp/plugins/<name>/`. The built-ins `issues` (the Issues panel: your Notion tickets, the repo's GitHub issues and the PRs awaiting your review), `personas`, `scripts`, `usage` and `zed` are plugins too. `rexomp plugin list|info|enable|disable|logs|setup`; a plugin's commands are `rexomp <plugin> <command>` and `/rx-<plugin>-<command>`. See architecture §16.

## State

`~/.local/state/rexomp/<project>-<hash>/` (`$XDG_STATE_HOME`) holds the project's state, and its memory in `memory/`; `~/.local/share/rexomp/omp/` and `~/.local/share/rexomp/claude/` the omp and Claude Code packages rexomp writes at launch (Codex uses the Claude Code one).
