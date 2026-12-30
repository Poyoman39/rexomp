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

A variable also applies to every pane opened from there: with `REXOMP_SPAWN__WORKTREE=false rexomp`, the master's rexompTabs and their children all work in the main checkout. Some keys do not reach new panes, which read them from your files: `agents.codex.sandbox`, `editor.command` and `worktree.tasks`, so that an agent cannot use a variable to get out of its limits; `plugins.*` and any key that looks like a secret, since a pane's command is visible to other programs. Variables are not recorded: `rexomp respawn` and `rexomp restart` use those of the shell that runs them. For a lasting setting, use the project's config: `rexomp config set <key> <value> --project`.

Project scripts (`init.sh`, `init-cleanup.sh`, `deploy.sh`) live in `~/.config/rexomp/projects/<project>/`, or in the repo's `.rexomp/`, which mirrors that dir. A user script, when present, wins over the repo one. `rexomp config` and `rexomp project script` write only your files, never `.rexomp/`.

## Trusting repo scripts

Repo scripts never run until you run `rexomp trust` in a terminal in the project: it shows each script and asks `Trust these scripts? [y/N]`. It is asked again whenever a repo script changes, and it refuses without a terminal, so an agent cannot trust for you. Until then, spawning a rexompTab refuses when its init or init-cleanup script comes from the repo (except with `spawn.worktree = false`, which runs no init), and the deploy panel does not run the repo's `deploy.sh`. A cloned repo cannot make rexomp run code without your trust; its `config.toml` always applies.

## Commands

- `rexomp config show [--origin]`, `config check`, `config path`.
- `rexomp config set <key> <value> [--project]`, `config unset`, `config edit-history`, `config undo`.
- `rexomp config add <key> --json '<object>'` and `config remove <key> --match <field>=<value>|--index <n>` change one entry of a list of tables, such as `worktree.tasks.list`. `config add subagents.<name>` creates a [subagent](#subagents), and `config unset subagents.<name>` removes it.
- `rexomp project script show|set|rm|history|undo|test <name>`.

## After a Rex restart

When the Rex server restarts, for example because Rex updated itself, your tabs come back but the programs in them do not. Run `rexomp rex-trust` once: it shows the line it adds to Rex's `~/.config/rex/init.lua` and asks before it writes. From then on Rex reopens each master and each active rexompTab in its own pane, on its own conversation, with its dashboard or Work pane, and the agents of `/rx-ask`, `/rx-dashboard`, `/rx-config` and your triggers in theirs. `rexomp doctor` says whether it is on.

- The agents wait for you, even one that was working. `rexomp_tab.respawn_note = "message"` makes the rexompTabs continue by themselves.
- Running [subagents](#subagents) end, and the agent that started them is told, which can start a turn; it can reopen them.
- Services (dev servers, watchers) are closed: ask the agent to start them again.
- Temporary triggers stay: only a master you start or resume yourself clears them.
- A variable you set by hand before `rexomp` is gone, `REXOMP_<SECTION>__<KEY>` included: only those that your shell's startup files set come back.
- An agent opened by a rexomp older than this feature is covered once it is reopened: `rexomp restart`.

That line is the only switch, for all your projects: to turn it off, remove it from `init.lua` and run `rex config reload`.

Without the line, the panes are empty shells: `rexomp resume` in each master's pane, then `rexomp respawn <name>…`, bring the conversations back; `rexomp resume` also reopens an ask, dashboard, trigger or config agent in its pane. `respawn` closes the empty shells it replaces, and refuses one where you run something.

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

omp is the default and the fully supported agent. rexomp also runs Claude Code (needs 2.1.348 or later; rexomp does not check it), OpenAI's Codex CLI (0.180.0 or later) and Google's Antigravity CLI (`agy`, 1.6.4 or later). When `agent.kind` is unset, rexomp picks omp or Claude Code, the first one installed, omp first. Codex and `agy` are never picked automatically: choose them with `agent.kind`, or [per role or per spawn](#per-role-and-per-spawn).

```toml
[agent]
kind = "claude"            # "omp" | "claude" | "codex" | "agy"
ask = "agy"                # one role only: master, rexomp_tab, child_tab, ask, setup, dashboard, trigger; unset = kind

[agents.claude.models]     # Claude Code models per role: master, rexomp_tab, child_tab, ask, setup, dashboard, trigger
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

[agents.agy.models]        # Antigravity models per role, same roles as above
master = "gemini-helium"   # `agy models` lists them
[agents.agy.effort]        # none | low | medium | high | xhigh | max, per role (each model accepts some of them)
master = "high"
```

`[models]` stays omp's model roles. `child_tab` is for [child tabs](#child-tabs); unset, they use what `rexomp_tab` says.

With Claude Code, rexomp loads its own plugin for each session and never writes to `~/.claude`. Claude Code's own one-time prompts (trusting the workspace, the bypass-permissions warning the first time an ask, setup, dashboard or trigger agent starts) are yours to answer.

With Codex, rexomp passes its hooks, prompt and settings on the command line of each session and never writes your Codex config. It marks the folder it starts Codex in as trusted for that session, so Codex shows no trust dialog, and Codex never asks for approvals: the sandbox and rexomp's write guards are the limits. See [Codex](#codex).

With `agy`, rexomp also passes everything on the command line of each session, trusts for that session the folders it starts agy in, and never writes your agy or Gemini settings. Its permission rules are added to your own for the session, they do not replace them; if agy's settings file is not valid JSON, rexomp refuses to start agy rather than drop your rules. agy never asks for approvals: rexomp's write guards, and for some roles a sandbox, are the limits. See [Antigravity](#antigravity-agy).

Short version: [Which agent does what](../README.md#which-agent-does-what).

| Feature | omp | Claude Code | Codex | Antigravity (`agy`) |
|---|---|---|---|---|
| **Basics** | | | | |
| Spawn a rexompTab | yes | yes | yes | yes |
| Wrap a rexompTab | yes | yes | yes | yes |
| Brief given at the start | yes | yes | yes | yes |
| Project memory (the master gets its index, then its updates) | yes | yes | yes | yes |
| **Messages** | | | | |
| Pings | yes | yes | yes | yes |
| Your half-typed message is kept when a ping comes | yes | yes | yes | yes |
| Ping delivered at once when the agent is idle | yes | yes | partly: it can take about 10 s to start | partly: in a new session, pings wait for your first message |
| Ping delivered after you interrupt a turn | partly: a new ping starts a turn, those already queued wait for your next message | partly: it waits for your next message | partly: it waits for your next message | yes, a ping already queued is sent again within half a minute |
| **Panes** | | | | |
| Subagent panes | yes | yes | yes | partly: not for a rexompTab's custom subagent types |
| Service panes | yes, for bash commands the agent names | yes, for every background Bash command | partly: only when the agent runs the command with `rexomp term`, as its prompt asks | yes, for every command the agent starts as a daemon |
| **Safety** | | | | |
| Write guards on file tools (only rexompTabs can edit the main checkout; memory only through rexomp) | yes | yes | yes | partly: not in a rexompTab's custom subagent types |
| Write refused when the guard itself fails | yes | yes | yes | yes |
| Sandbox by role, limiting what shell commands write | no, rexomp adds none | no, rexomp adds none | yes, every role; see [Codex](#codex) | partly: master, ask, setup, dashboard, and trigger without a worktree; not rexompTabs |
| Warning when a turn of an ask, trigger, setup or dashboard agent changed the main checkout | yes | yes | yes | yes |
| **Tracking** | | | | |
| Agent status (working, waiting, idle) | yes | yes | yes | yes |
| Work pane todo | yes | partly: after a resume, the older tasks are missing | partly: when the agent keeps a plan; after a resume, empty until the next plan | yes, when the model keeps a plan; some models rarely do |
| Model of each tab | yes | yes | yes | yes |
| Token count of each tab | yes, subagents included | partly: without its subagents | partly: without its subagents | partly: without its subagents |
| Cost in dollars of each tab | yes | no, shows $0.00 | no, shows $0.00 | no, shows $0.00 |
| Work pane screenshots | yes, from the agent's last report | yes, from its last reply that names images | yes, from its last reply that names images | yes, from its last reply that names images |
| Usage meters | yes | yes | yes | yes |
| **Comfort** | | | | |
| `/rx-*` commands | yes | yes | yes, typed `rx-<name>` | yes |
| Plugin commands (`/rx-<plugin>-<command>`) | yes | yes | yes, typed `rx-<plugin>-<command>` | yes |
| Session resume (respawn, `rexomp resume`) | yes | yes | yes | yes |
| Agent per role (`agent.<role>`), per spawn and at launch for the master (`--agent`) | yes | yes | yes | yes |
| Hands work to subagents of another agent, and can be one ([optional](#subagents)) | yes | yes | yes | yes |
| Model per role | yes, `models.<role>` | yes, `agents.claude.models.<role>` | yes, `agents.codex.models.<role>` | yes, `agents.agy.models.<role>` |
| Effort per role | yes, at the end of the model (`opus:high`) | yes, `agents.claude.effort.<role>` | yes, `agents.codex.effort.<role>` | yes, `agents.agy.effort.<role>` |
| Picked automatically when nothing is set | yes, first | yes, when omp is not installed | no | no |

With Claude Code, every command the agent runs in the background opens a service pane, so background builds and tests get one too, not only dev servers. Your Claude Code permission rules (allow, ask, deny) apply to the command as the agent wrote it, so they need no change. An ask or deny rule that matches the rewritten `rexomp term …` command applies too.

The usage meters do not depend on the agent of the tab. rexomp asks Claude Code, Codex and Antigravity themselves, each only when your config uses it, for a role or an enabled subagent. Antigravity's card shows its Gemini limits only, not those of its Claude and GPT models. Every other provider comes from `omp usage`, when omp is installed and signed in to it. A login with an API key has no quota to show, and a card says `unavailable` when nobody could give its figures.

### Per role and per spawn

Each role can run its own agent, for example a sandboxed one for questions:

```sh
rexomp config set agent.ask agy                      # questions run in Antigravity, everywhere
rexomp config set agent.rexomp_tab codex --project   # rexompTabs run in Codex, in this project
```

The roles are `master`, `rexomp_tab`, `child_tab`, `ask`, `setup`, `dashboard` and `trigger`. For one tab only, name the agent when you ask ("spawn this with codex"), or pass `--agent <kind>` to `rexomp spawn` or `rexomp ask`. For one master only, start it with the flag:

```sh
rexomp --agent claude --model opus   # one fresh master on Claude Code; the settings do not change
```

rexomp takes the first of these that is set:

1. `--agent` (`rexomp`, `rexomp master`, spawn and ask);
2. the role's key, such as `agent.ask`; for a child tab, `agent.child_tab`, then `agent.rexomp_tab`;
3. `agent.kind`;
4. omp or Claude Code, the first one installed.

A role's key wins over `agent.kind` whatever the layer: a global `agent.ask` also applies in a project that sets its own `agent.kind`. In the same way, a global `agent.child_tab` wins over a project's `agent.rexomp_tab`.

**Not installed.** rexomp never replaces an agent you named, with the flag or a key, by another one. If it is not installed, rexomp refuses with a message that names the agent and where the choice came from; a master, a spawn or an ask is refused before anything is created.

**Models and effort.** `--model` takes a model of the chosen agent, and `--effort` one of its effort levels. Each one left out comes from that agent's own settings for the role: `models.*` for omp, `agents.claude.*`, `agents.codex.*` or `agents.agy.*` for the others. A level the agent does not have is refused before anything is created. With omp the levels are `off`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `persistent` and `auto`, and `--effort` wins over a level at the end of the model; the other agents take those of their `effort` keys. `--effort` exists on `rexomp`, `rexomp master`, `resume`, `spawn` and `respawn`.

**Mixing.** Two roles can share an agent and use different models, or use different agents. For example, omp for both, with a model each:

```sh
rexomp config set agent.kind omp
rexomp config set models.master openai-codex/gpt-6.2-sol       # any model omp knows
rexomp config set models.rexomp_tab anthropic/claude-opus-5-6
```

A rexompTab can also spawn a child tab that runs another agent: ask it ("spawn a child with codex"), and it shows you the agent before creating the tab.

**Coming from `agent.kind = "command"`.** Running any other terminal agent was removed in 1.60.0. A config that still says `command` is not rewritten: starting an agent from it is refused, with the file and line of the setting. Pick another agent:

```sh
rexomp config set agent.kind claude    # omp, claude, codex or agy; add --project if you set it for one project
rexomp config unset agents.command     # its old settings, now ignored with a warning
```

A rexompTab started with `command` cannot be reopened: finish it with `rexomp wrap --slug <slug>`, or spawn a new one. Such a master cannot be resumed: start a new one with `rexomp`.

#### Child tabs

A child tab is a rexompTab that another rexompTab spawned. It can have its own agent, model and effort:

```sh
rexomp config set agent.child_tab omp
rexomp config set models.child_tab anthropic/claude-opus-5-6:high   # omp: the effort is at the end of the model
rexomp config set agents.claude.models.child_tab opus               # used when children run on Claude Code
rexomp config set agents.claude.effort.child_tab high
```

Each key left out falls back to the same key of `rexomp_tab`, so without any of them children start like the other rexompTabs. A child never takes the agent, model or effort of its parent: a tab you started with `--agent codex` still has children on the agent your settings name.

#### What stays

A master or a rexompTab records its agent, model and effort when it starts. Respawn, `rexomp resume`, `rexomp restart` and the dashboard reopen it with them, even if you changed your settings since. So:

- changing `agent.*`, `models.*` or `agents.*` applies to the masters and tabs started afterwards;
- to change the model or the effort of one that exists, reopen it with `rexomp respawn <slug> --model <model> --effort <level>`, or `rexomp resume` with the same flags for a master. Give only one to keep the other. The new value is recorded. With omp, a level at the end of the model is part of the model, so a new `--model` replaces it too, but an `--effort` given before still wins over the level of a new model;
- its agent cannot change, since a session belongs to its agent: neither command takes `--agent`;
- a model you change inside the agent (its own `/model`) is not recorded: the recorded one comes back when it reopens;
- with omp, a model role such as `@rexomp-tab` is recorded by its name: changing the model behind it in omp's own settings still changes the tab.

A master or tab started before 1.63.0 recorded only its agent, and the model you gave with `--model`. The rest still comes from your settings each time it reopens.

What it may do with [subagents](#subagents) is not recorded: it is read from your settings at each start, so a respawn is enough to apply a change.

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

### Antigravity (`agy`)

`agent.kind = "agy"` runs `agy`, Google's Antigravity CLI, from your `PATH`. rexomp refuses a version older than 1.6.4. Start `agy` once yourself first, to sign in and answer its first-run screens (theme, terms).

```sh
rexomp config set agent.kind agy            # everywhere
rexomp config set agent.kind agy --project  # this project only
```

**Commands** keep their names: `/rx-spawn fix the login page`, `/rx-wrap`. Only you can start them, the model cannot.

**Pings** go through agy's own local API, so nothing is typed into your session and a half-written message stays as it is. agy shows them as system messages. A ping that comes during a turn is read at the agent's next step; if you interrupt that turn first, it is sent again within half a minute. In a session where you have not sent anything yet, agy starts no turn by itself: pings, and the dashboard's deliver key `i`, wait for your first message.

**Service panes** open for each command the agent starts as a daemon, such as a dev server.

**Subagents.** agy runs rexomp's hooks only in its `self` subagents, so rexomp turns its `research` subagents into `self` ones told to change nothing. For the sandboxed agents below, every other type becomes `self` too, and they cannot define new types. A rexompTab keeps your custom types, but those run without rexomp's write guards and open no pane. agy's `/swarm` workers have not been tested with rexomp.

**Todo.** The Work pane shows the agent's plan when it keeps one. That depends on the model: some rarely do.

**Sandbox.** It depends on the role, and there is no setting for it:

- A rexompTab, and a trigger agent working in a PR worktree, run without agy's sandbox, which refuses commits in a worktree. Their commands may write anywhere you can, as with Claude Code.
- The other agents (master, ask, setup, dashboard, and a trigger agent without a worktree) run in agy's sandbox, with your checkout read-only for file edits and commands. Only a single plain `rexomp …` or `rex …` command runs outside it: rexomp needs that to spawn tabs and open panes. A command that combines one with something else (`;`, `&&`, a pipe, a redirection) stays inside and fails. Text fed to that command with a quoted heredoc (`<<'EOF'`) is accepted. Commands the agent starts as a daemon also run outside it, in their service pane.

These sandboxed agents cannot use agy's `run_workflow` tool: it runs Python that the sandbox does not hold. rexompTabs can.

The sandbox prevents accidents. It is not a security boundary: folders other than your checkout stay writable, and daemons and commands started with `rexomp term` or `rex` run outside it.

## Subagents

A subagent is another agent, of any kind and model, that your agents hand work to. It is a real session running in the background of your Rex session, in no tab, and its answer comes back to the agent that started it as a ping. Each agent also has subagents of its own, which it runs itself; those are called native below.

When a subagent's `agent` is also the one that calls it, rexomp does not start a second session: it gives your definition to that agent as one of its native subagents, with the same name, description, model, effort and `prompt`. An omp tab with a `task` subagent on omp calls it with its own `task` tool and waits for it its own way. This works on omp, Claude Code and Codex. Antigravity cannot give a subagent a model and an effort of its own, so there it stays a separate session, and so does a definition the agent could not follow exactly:

- an `effort` it does not have, or an omp `@role` that omp does not know;
- a name it reserves: `main` and `sub` on omp, `fork` on Claude Code, the setting names of `[agents]` on Codex, such as `enabled`;
- on omp, a name one of your own agent files already has, in `~/.omp/agent/agents/` or the project's `.omp/agents/`;
- on Claude Code, a `model` while `CLAUDE_CODE_SUBAGENT_MODEL_FORCE` is set.

A native one replaces the agent's built-in subagent of the same name, such as omp's `task`. While an omp agent has one with an `effort`, a `:level` in its `model` or a `@role`, omp's `task.capEffortAtParent` is off for that agent: it would lower that effort to the caller's.

This is opt-in: until you define a subagent, nothing changes, neither the agents' prompts nor their panes.

A full example: rexompTabs on Antigravity, which hand code to omp with an Opus model and reviews to a read-only Codex.

```toml
[agent]
rexomp_tab = "agy"

[subagents]
use = "prefer"

[subagents.coder]
description = "Writes and fixes code"
agent = "omp"
model = "anthropic/claude-opus-5-6"

[subagents.reviewer]
description = "Reviews a diff and lists the bugs, without changing anything"
agent = "codex"
write = false
```

The same with commands:

```sh
rexomp config set agent.rexomp_tab agy
rexomp config add subagents.coder --json '{"description":"Writes and fixes code","agent":"omp","model":"anthropic/claude-opus-5-6"}'
rexomp config add subagents.reviewer --json '{"description":"Reviews a diff and lists the bugs, without changing anything","agent":"codex","write":false}'
rexomp config set subagents.coder.model anthropic/claude-sonnet-5 --project   # another model, in this project
rexomp config unset subagents.reviewer
```

A new subagent needs `config add`, which sets its fields together: `config set` changes one field and is refused while `description` or `agent` is missing.

| Field | |
|---|---|
| `description` | Required. What to hand it: your agents choose from this sentence. |
| `agent` | Required. `omp`, `claude`, `codex` or `agy`. |
| `model`, `effort` | Default to the agent's own; for a native one, to what the agent gives its own subagents, usually its own model and effort. Give values that agent accepts. |
| `write` | Default `true`: it may write what its caller may, never more, so a master's subagent only reads the checkout. `false` makes it read-only. On Linux, a read-only subagent that is a separate session is refused on omp, Claude Code and agy; use Codex. |
| `prompt` | Extra instructions for it. |
| `roles` | Who sees it and may start it: a list of `master`, `rexomp_tab`, `child_tab`, `ask`, `setup`, `dashboard`, `trigger`. Default: every role. There is no fallback here: `rexomp_tab` means the tabs that are not children, `child_tab` the children. An empty list is an error; use `enabled = false`. |
| `explicit` | Default `false`. `true`: your agents never start it on their own initiative, only when you, or a skill or an instruction they are running, name it. |
| `enabled` | Default `true`. `false` keeps the definition unused, for example in one project. |

A read-only native subagent has no tool that writes files and is told to change nothing, but nothing else holds its shell commands. A separate session also runs in a sandbox. If that matters more than the native way, start it with `rexomp sub <name>`, which always opens a separate session.

The limits of `write` prevent accidents. They are not a security boundary: a read-only subagent still reads all your files, uses the network and writes temporary folders, and one on Codex can start commands outside its sandbox through Rex if it tries to.

The name uses lowercase letters, digits, `-` and `_`. `use`, `use_by_role`, `send`, `show`, `hide`, `open`, `stop`, `ls`, `wait` and `help` are reserved. A plugin of yours named `sub` is hidden by the `rexomp sub` command.

### When agents use them

In this section, yours are all your definitions, the ones that became native included, and the native ones are those the agent brings itself.

`subagents.use` says when your agents use them, and `subagents.use_by_role.<role>` says it for one role:

| Policy | What the agent does by itself | What it can still start by name |
|---|---|---|
| `prefer` (default) | Hands work to yours whenever a piece of it fits a description. Native ones stay available. | Those with `explicit = true` |
| `only` | The same, and native ones are refused | Those with `explicit = true` |
| `ask` | Uses none of yours. Native ones stay available. | All of yours, when you ask for one |
| `native` | Hands work to its native ones and to those of yours that became native, not to your others | All of yours, when you, or a skill or an instruction it is running, name one |
| `off` | Uses none of yours, as if none were defined. Native ones stay available. | None: `rexomp sub` refuses |

`only` breaks what relies on native subagents: skills that start them (parallel reviewers, for example), Claude Code skills that fork, and agy's `/swarm`. When every subagent a role sees is `explicit`, `only` refuses no native one, since nothing would replace them.

A role without its own policy follows `subagents.use`; a child tab follows `use_by_role.child_tab`, then `use_by_role.rexomp_tab`, then `subagents.use`. An agent sees only the subagents its `roles` allow, and `rexomp sub <name>` refuses the others, naming the key to change. From a plain shell pane, you can start any enabled one, unless `subagents.use` is `off`. Like `write`, this prevents mistakes and is not a security boundary.

### Example: another agent for each level

The master runs on Codex. The tabs it spawns run on Antigravity and hand their work to three Claude Code subagents. Their child tabs run on omp and use omp's native subagents. A review subagent is there for every role, but only when it is named, for example by a review skill.

```toml
[agent]
master = "codex"
rexomp_tab = "agy"
child_tab = "omp"

[models]
child_tab = "anthropic/claude-opus-5-6:high"

[agents.codex.models]
master = "gpt-6.3-astra"
[agents.codex.effort]
master = "high"

[agents.agy.models]
rexomp_tab = "gemini-4-neon-high"
[agents.agy.effort]
rexomp_tab = "high"

[subagents]
use = "prefer"
[subagents.use_by_role]
child_tab = "native"

[subagents.task]
description = "Writes and fixes code"
agent = "claude"
model = "claude-opus-5-6"
roles = ["rexomp_tab"]

[subagents.scout]
description = "Explores the code and answers questions about it, without changing anything"
agent = "claude"
model = "claude-sonnet-5-5"
write = false
roles = ["rexomp_tab"]

[subagents.sonic]
description = "Makes small mechanical changes that are fully specified"
agent = "claude"
model = "claude-sonnet-5-6"
roles = ["rexomp_tab"]

[subagents.review-security]
description = "Reviews a diff for security problems, without changing anything"
agent = "codex"
write = false
explicit = true
```

The same with commands:

```sh
rexomp config set agent.master codex
rexomp config set agent.rexomp_tab agy
rexomp config set agent.child_tab omp
rexomp config set models.child_tab anthropic/claude-opus-5-6:high
rexomp config set agents.codex.models.master gpt-6.3-astra
rexomp config set agents.codex.effort.master high
rexomp config set agents.agy.models.rexomp_tab gemini-4-neon-high
rexomp config set agents.agy.effort.rexomp_tab high
rexomp config set subagents.use prefer
rexomp config set subagents.use_by_role.child_tab native
rexomp config add subagents.task --json '{"description":"Writes and fixes code","agent":"claude","model":"claude-opus-5-6","roles":["rexomp_tab"]}'
rexomp config add subagents.scout --json '{"description":"Explores the code and answers questions about it, without changing anything","agent":"claude","model":"claude-sonnet-5-5","write":false,"roles":["rexomp_tab"]}'
rexomp config add subagents.sonic --json '{"description":"Makes small mechanical changes that are fully specified","agent":"claude","model":"claude-sonnet-5-6","roles":["rexomp_tab"]}'
rexomp config add subagents.review-security --json '{"description":"Reviews a diff for security problems, without changing anything","agent":"codex","write":false,"explicit":true}'
```

The master sees none of the first three, because their `roles` name only `rexomp_tab`; add `"master"` there if it should hand them work too. On the master, which runs on Codex, `review-security` is a native subagent. On Linux, a read-only subagent has to run on Codex, `scout` included.

### Panel and files

`ui.subagent_view` chooses how subagents show: `panel` lists yours and the native ones in one panel, `panes` opens a pane for each native subagent, and `auto` (default) is the panel once a subagent is enabled, else the panes.

Each subagent is a card: the icon of its agent, its title and state, then its name, model, effort, tokens, cost and time. The title says what this one does: the agent that starts it gives it (`rexomp sub <name> --title "Fix parser tests" "<task>"`), else it is the start of the task. For a native one, it is the name or description its caller gave. A panel too low for all the cards lists them one per line. The icons come from the glyphs of your Rex.app, on macOS; elsewhere, and with `ui.button_images = false`, a colored symbol replaces them.

The panel opens by itself with the first subagent and closes 15 seconds after the last one is done. A finished or failed subagent closes after 15 seconds too, shown or not, unless you moved it to its own tab or work in it; `rexomp sub send <id> "…"` reopens it where it stopped. On the selected one, Enter shows the subagent, `h` hides it, and for yours `t` moves it to its own tab and `x` stops it. `rexomp sub ls` lists yours too.

Definitions merge field by field across your files (layers 3 to 5 of [the list](#where-settings-live)); a list such as `roles` is replaced, not merged. The repo's `.rexomp/config.toml` cannot define subagents: a cloned repo would send your code to a provider and spend your money. Its `[subagents]` is ignored with a warning, and so are `REXOMP_SUBAGENTS__*` variables. A definition with a mistake is reported by `rexomp config check` and stays off until you fix it.

Changes apply to agents started afterwards, respawned and resumed ones included.

## Ask agent

`ask.enabled = true` enables `/rx-ask` and `rexomp ask`: an ask agent in its own tab, opened only on demand, and the Ask button of the `actions` template. Off by default.

## Dashboard

`/rx-dashboard` edits `~/.config/rexomp/dashboard/dashboard.toml` (or `projects/<project>.toml`) over the built-in default; `rexomp dashboard schema` lists what a definition may hold.

## Triggers

Triggers act on new events on their own; none runs until you add one. Ask any rexomp agent ("tell me when someone comments on my PRs", "open a rexompTab for each new review on my PRs"), and it writes `~/.config/rexomp/triggers/<id>.toml` (or `projects/<project>/<id>.toml` for one project) with `rexomp trigger set`. Sources: `builtin:github.pr_review` (new reviews and comments on your open PRs), `builtin:github.pr_status` (one of your open PRs is ready, all checks passed and review approved, or its checks failed; `notify` only: the master asks you whether the PR's rexompTab should merge it or fix it), `builtin:notion.assigned` (new tickets in the Issues plugin's Notion sources) and `builtin:command` (runs `command` with `sh -c` in the main checkout and fires when its exit code or output changes). `rexomp trigger set <id> --temp` makes a temporary trigger for the project, removed at the next master start; the Triggers panel's `+` after the title (or `c`) asks the setup agent for one. `action = "notify"` makes the master tell you and propose what to do; `action = "spawn"` makes rexomp open a rexompTab right away from the trigger's brief template, without going through the master. The first poll only records what already exists, so enabling a trigger never floods the inbox. `rexomp trigger list` shows each trigger's last run, last error and seen count. See architecture §16.9.

## Plugins

Plugins live in `~/.config/rexomp/plugins/<name>/`. The built-ins `issues` (the Issues panel: your Notion tickets, the repo's GitHub issues and the PRs awaiting your review), `personas`, `scripts`, `usage` and `zed` are plugins too. `rexomp plugin list|info|enable|disable|logs|setup`; a plugin's commands are `rexomp <plugin> <command>` and `/rx-<plugin>-<command>`. See architecture §16.

## State

`~/.local/state/rexomp/<project>-<hash>/` (`$XDG_STATE_HOME`) holds the project's state, and its memory in `memory/`; `~/.local/state/rexomp/icons/` the agent icons of the panel of subagents, which you can delete; `~/.local/share/rexomp/omp/` and `~/.local/share/rexomp/claude/` the omp and Claude Code packages rexomp writes at launch (Codex and agy use the Claude Code one).
