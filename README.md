<p align="center">
  <img src="assets/social-preview.png" alt="Rexomp" width="640">
</p>

<p align="center">
  <b>Your AI dev workspace in the terminal: master agents per project, rexompTabs in their own worktrees, one shared memory.</b>
</p>

<p align="center">
  <a href="https://github.com/Poyoman39/rexomp/releases/latest"><img src="https://img.shields.io/github/v/release/Poyoman39/rexomp" alt="Latest release"></a>
  <a href="COPYING.LESSER"><img src="https://img.shields.io/badge/license-LGPL--3.0-blue" alt="License: LGPL v3"></a>
</p>

<p align="center"><a href="assets/rexomp.mp4"><img src="assets/rexomp.webp" width="100%" alt="rexomp in action: the master spawns a rexompTab, its Work pane shows progress, then the work is wrapped and the dashboard shows it done"></a></p>

## Install

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Poyoman39/rexomp/releases/latest/download/rexomp-installer.sh | sh
```

The installer puts `rexomp` in `~/.cargo/bin`, and also installs [omp](https://github.com/can1357/oh-my-pi) if it is missing, and [Rex](https://www.superlogical.com/rex/docs) on Linux. Rexomp then keeps itself up to date: see [Updates](docs/updates.md). omp is the default agent; Claude Code, Codex and Antigravity work too: see [Agents](docs/configuration.md#agents).

Or with Homebrew (it updates with `brew upgrade`, not by itself):

```sh
brew trust poyoman39/tap
brew install poyoman39/tap/rexomp
```

Installing from a checkout: [Development](docs/development.md).

## What it looks like

![The main tab: the master agent on the left, its dashboard on the right](assets/screenshots/main-tab.png)
*The main tab: talk to the master agent on the left, see where every rexompTab stands on the right.*

## Quick start

1. Open a Rex terminal and `cd` into your git repository.
2. Run `rexomp`: a master agent opens with its dashboard.
3. Ask it for work (`/rx-spawn`), talk to a rexompTab in its tab, and `/rx-wrap` when it is done, or ask it to wrap itself. `/rx-config` changes settings, `/rx-dashboard` reshapes the dashboard.

Settings, project scripts, plugins, the dashboard and where the memory lives: [Configuration](docs/configuration.md).

## What it does

- **Master agents, as many as you like.** A master spawns rexompTabs, keeps the project's memory and wraps them up when they are done, with a dashboard beside it. `rexomp` always starts a new one, even when another is live; pings go to the most recently active. → [Dashboard](docs/configuration.md#dashboard)

- **One tab and one worktree per rexompTab.** Each rexompTab gets its own git worktree and Rex tab, with a `Work` pane showing its task, todo, commits, pull request and review feedbacks, and buttons to `Wrap`, `Rebase`, `Address review` or `Reinit` it.

- **Code review with dinoculus.** `rexomp review` opens a rexompTab, a worktree or a GitHub PR URL in [dinoculus](https://github.com/Poyoman39/dinoculus); on a rexompTab with a PR, you pick at submit where your comments go: its agent, a GitHub review on the PR, or both; a PR URL review goes to the PR's threads.

- **Back where you were.** Run `rexomp rex-trust` once, and after a restart of Rex every master and rexompTab reopens in its own tab, on its own conversation. → [After a Rex restart](docs/configuration.md#after-a-rex-restart)

- **Create a tab from your tickets.** The Issues panel lists your Notion tickets, the repository's GitHub issues and the pull requests awaiting your review; `Create tab` asks the master for a rexompTab.

- **Triggers.** Opt in to new reviews and comments on your pull requests, or new Notion tickets, and the master tells you about each one, or rexomp opens a rexompTab for it right away. → [Triggers](docs/configuration.md#triggers)

- **A dashboard that is yours.** Build it from panel templates (Issues, Worktrees, Actions), add your own buttons, pick a color theme, or ask `/rx-dashboard` to reshape it. → [Dashboard](docs/configuration.md#dashboard)

- **Plugins.** Built-in `issues`, `zed`, `personas`, `scripts` and `usage`, plus your own as external plugins, each with its `rexomp <plugin>` commands. → [Plugins](docs/configuration.md#plugins)

- **Optional onboarding.** The first launch runs on defaults and offers `rexomp onboard`, which walks you through settings, dashboard templates and theme; a what's new panel shows what a new version added.

- **omp, Claude Code, Codex or Antigravity.** omp is the default and fully supported agent. Set `agent.kind = "claude"` to run Claude Code, `"codex"` to run OpenAI's Codex CLI, or `"agy"` to run Google's Antigravity CLI, with a few features missing. You can also pick the agent per role (`agent.ask = "agy"`), for one tab (`rexomp spawn … --agent codex`) or for one master (`rexomp --agent claude`). → [Which agent does what](#which-agent-does-what)

- **Subagents in plain sight.** Each subagent opens in its own pane beside the agent that runs it.

- **Mix agents (optional).** Define subagents of any agent and model, and your agents hand them work by themselves. → [Mixing agents](#mixing-agents-optional)

- **Pistache keeps watch.** Leave rexomp idle and the screensaver starts; any key brings your screen back.

## Mixing agents (optional)

Skip this if one agent is enough for you: until you define a subagent, nothing changes.

A subagent is a second agent, of any kind and model, that your agents hand work to. It runs in the background of your Rex session, you can show its pane at any time, and its answer comes back to the agent that asked. If it is of the same kind as that agent (omp, Claude Code or Codex), it becomes one of that agent's own subagents instead. For example, rexompTabs on Antigravity that leave the code to omp with an Opus model:

```toml
# ~/.config/rexomp/config.toml
[agent]
rexomp_tab = "agy"

[subagents.coder]
description = "Writes and fixes code"
agent = "omp"
model = "anthropic/claude-opus-5-6"
```

A subagent never has more rights than the agent that started it, so a master's only reads your code, and it stops with that agent. On Linux, a read-only subagent has to run on Codex, the only one that can enforce it there. All the settings: [Subagents](docs/configuration.md#subagents).

## Which agent does what

Pick the agent you like: they all spawn, wrap and share the same memory. omp does the most, the others come close. Details and settings: [Agents](docs/configuration.md#agents).

✅ yes · 🟡 partly · ❌ no

| | omp | Claude Code | Codex | Antigravity CLI (`agy`) |
|---|---|---|---|---|
| **Basics** | | | | |
| Spawn a rexompTab | ✅ | ✅ | ✅ | ✅ |
| Wrap a rexompTab | ✅ | ✅ | ✅ | ✅ |
| Starts with its brief | ✅ | ✅ | ✅ | ✅ |
| Project memory | ✅ | ✅ | ✅ | ✅ |
| **Messages** | | | | |
| Gets rexomp's pings | ✅ | ✅ | ✅ | ✅ |
| Your half-typed message is kept | ✅ | ✅ | ✅ | ✅ |
| Ping delivered at once when idle | ✅ | ✅ | 🟡 up to 10 s | 🟡 new session: after your first message |
| Ping delivered after you interrupt a turn | 🟡 new ones only <sup>1</sup> | 🟡 after your next message | 🟡 after your next message | ✅ |
| **Panes** | | | | |
| A pane per subagent | ✅ | ✅ | ✅ | 🟡 not your own types <sup>2</sup> |
| A pane per service (dev server, watcher) | ✅ | ✅ | 🟡 if the agent asks for it <sup>3</sup> | ✅ |
| **Safety** | | | | |
| Write guards on file tools | ✅ | ✅ | ✅ | 🟡 not your own subagent types <sup>2</sup> |
| Write refused when the guard fails | ✅ | ✅ | ✅ | ✅ |
| Sandbox by role | ❌ none added | ❌ none added | ✅ | 🟡 not rexompTabs <sup>4</sup> |
| Warning when the main checkout changed | ✅ | ✅ | ✅ | ✅ |
| **Tracking** | | | | |
| Agent status | ✅ | ✅ | ✅ | ✅ |
| Todo in the Work pane | ✅ | 🟡 older tasks lost on resume | 🟡 empty on resume until the next plan | ✅ |
| Model in use | ✅ | ✅ | ✅ | ✅ |
| Token count | ✅ | 🟡 without subagents | 🟡 without subagents | 🟡 without subagents |
| Cost in dollars | ✅ | ❌ shows $0.00 | ❌ shows $0.00 | ❌ shows $0.00 |
| Screenshots in the Work pane | ✅ | ✅ | ✅ | ✅ |
| Usage panel <sup>5</sup> | ✅ | ✅ | ✅ | ✅ |
| **Comfort** | | | | |
| `rx-` commands | ✅ | ✅ | ✅ without the slash | ✅ |
| Plugin commands | ✅ | ✅ | ✅ without the slash | ✅ |
| Session resume | ✅ | ✅ | ✅ | ✅ |
| Agent per role (`agent.<role>`), per spawn and at launch for the master (`--agent`) | ✅ | ✅ | ✅ | ✅ |
| Hands work to subagents of another agent, and can be one ([optional](#mixing-agents-optional)) | ✅ | ✅ | ✅ | ✅ |
| Model per role | ✅ | ✅ | ✅ | ✅ |
| Effort per role | ✅ | ✅ | ✅ | ✅ |
| Picked automatically | ✅ first | ✅ without omp | ❌ you choose it | ❌ you choose it |

<sup>1</sup> Pings already queued wait for your next message.<br>
<sup>2</sup> In a rexompTab, the subagent types you defined yourself get no pane and no write guards.<br>
<sup>3</sup> Only when the agent starts the service with `rexomp term`, as its prompt tells it to.<br>
<sup>4</sup> For the master, ask, setup and dashboard agents, and trigger agents without a worktree.<br>
<sup>5</sup> Read from each agent your config uses; other providers are read through omp, when it is installed and signed in to them.

Sandboxes prevent accidents; they are not a security boundary.

## Meet Pistache

Pistache is a Branchiosaurus Rex: half π, half T-rex, all appetite. Leave your screen alone for a while and it eats your letters, never your code. Its arms are too short to push to main, so it lets you do that. *Piii-RAWR!*

<img src="assets/pistache-asleep.png" alt="Pistache asleep" width="240">

---

[Documentation](docs/README.md) · [Releases](https://github.com/Poyoman39/rexomp/releases) · LGPL v3: see [COPYING.LESSER](COPYING.LESSER) and [COPYING](COPYING).
