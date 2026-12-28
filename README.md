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

- **Create a tab from your tickets.** The Issues panel lists your Notion tickets, the repository's GitHub issues and the pull requests awaiting your review; `Create tab` asks the master for a rexompTab.

- **Triggers.** Opt in to new reviews and comments on your pull requests, or new Notion tickets, and the master tells you about each one, or rexomp opens a rexompTab for it right away. → [Triggers](docs/configuration.md#triggers)

- **A dashboard that is yours.** Build it from panel templates (Issues, Worktrees, Actions), add your own buttons, pick a color theme, or ask `/rx-dashboard` to reshape it. → [Dashboard](docs/configuration.md#dashboard)

- **Plugins.** Built-in `issues`, `zed`, `personas`, `scripts` and `usage`, plus your own as external plugins, each with its `rexomp <plugin>` commands. → [Plugins](docs/configuration.md#plugins)

- **Optional onboarding.** The first launch runs on defaults and offers `rexomp onboard`, which walks you through settings, dashboard templates and theme; a what's new panel shows what a new version added.

- **omp, Claude Code, Codex, Antigravity, or your own agent.** omp is the default and fully supported agent. Set `agent.kind = "claude"` to run Claude Code, `"codex"` to run OpenAI's Codex CLI, `"agy"` to run Google's Antigravity CLI, or `"command"` to run any other terminal agent (Gemini CLI, …), with a few features missing. → [Agents](docs/configuration.md#agents)

- **Subagents in plain sight.** Each subagent opens in its own pane beside the agent that runs it.

- **Pistache keeps watch.** Leave rexomp idle and the screensaver starts; any key brings your screen back.

## Meet Pistache

Pistache is a Branchiosaurus Rex: half π, half T-rex, all appetite. Leave your screen alone for a while and it eats your letters, never your code. Its arms are too short to push to main, so it lets you do that. *Piii-RAWR!*

<img src="assets/pistache-asleep.png" alt="Pistache asleep" width="240">

---

[Documentation](docs/README.md) · [Releases](https://github.com/Poyoman39/rexomp/releases) · LGPL v3: see [COPYING.LESSER](COPYING.LESSER) and [COPYING](COPYING).
