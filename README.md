<p align="center">
  <img src="assets/social-preview.png" alt="Rexomp" width="640">
</p>

<p align="center">
  <b>Your AI dev workspace in the terminal: a master agent per project, rexompTabs in their own worktrees, one shared memory.</b>
</p>

<p align="center">
  <a href="https://github.com/Poyoman39/rexomp/releases/latest"><img src="https://img.shields.io/github/v/release/Poyoman39/rexomp" alt="Latest release"></a>
  <a href="COPYING.LESSER"><img src="https://img.shields.io/badge/license-LGPL--3.0-blue" alt="License: LGPL v3"></a>
</p>

## Install

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Poyoman39/rexomp/releases/latest/download/rexomp-installer.sh | sh
```

The installer puts `rexomp` in `~/.cargo/bin`, and also installs [omp](https://github.com/can1357/oh-my-pi) if it is missing, and [Rex](https://www.superlogical.com/rex/docs) on Linux. Rexomp then keeps itself up to date: see [Updates](docs/updates.md).

Installing from a checkout: [Development](docs/development.md).

## What it looks like

![The main tab: the master agent on the left, its dashboard on the right](assets/screenshots/main-tab.png)
*The main tab: talk to the master agent on the left, see where every rexompTab stands on the right.*

![A rexompTab: an agent working on its task, with its Work pane](assets/screenshots/worktree-tab.png)
*A rexompTab: one agent on one task, and a Work pane with its buttons and live progress.*

## Quick start

1. Open a Rex terminal and `cd` into your git repository.
2. Run `rexomp`: a master agent opens with its dashboard.
3. Ask it for work (`/rx-spawn`), talk to a rexompTab in its tab, and `/rx-wrap` when it is done. `/rx-config` changes settings, `/rx-dashboard` reshapes the dashboard.

Settings, project scripts, plugins, the dashboard and where the memory lives: [Configuration](docs/configuration.md).

## What it does

- **One master agent per project.** It spawns rexompTabs, keeps the project's memory and wraps them up when they are done, with a dashboard beside it. → [Dashboard](docs/configuration.md#dashboard)

  ![The master agent next to its dashboard](assets/screenshots/feature-master.png)

- **One tab and one worktree per rexompTab.** Each rexompTab gets its own git worktree and Rex tab, with a `Work` pane showing its task, todo, commits and pull request, and buttons to `Wrap`, `Rebase`, `Address review` or `Reinit` it.

  ![A rexompTab next to its Work pane and buttons](assets/screenshots/feature-rexomptab.png)

- **Start work from your tickets.** The Issues panel lists your Notion tickets, the repository's GitHub issues and the pull requests awaiting your review; `Start work` asks the master for a rexompTab.

  ![The Issues panel with Start work, and the master spawning a rexompTab](assets/screenshots/feature-issues.png)

- **Triggers.** Opt in to new reviews and comments on your pull requests, or new Notion tickets, and the master tells you about each one or opens a rexompTab for it right away. → [Triggers](docs/configuration.md#triggers)

  ![A trigger message in the master, next to the Triggers panel](assets/screenshots/feature-triggers.png)

- **A dashboard that is yours.** Add panels from templates (Issues, Worktrees, Actions) or ask `/rx-dashboard` to reshape it. → [Dashboard](docs/configuration.md#dashboard)

  ![A customized dashboard with extra panels](assets/screenshots/feature-dashboard.png)

- **Guided first run.** Onboarding walks you through settings and dashboard templates, and a what's new panel shows what a new version added.

  ![Onboarding settings next to the what's new panel](assets/screenshots/feature-onboarding.png)

- **Subagents in plain sight.** Each subagent opens in its own pane beside the agent that runs it.

  ![Two subagent panes above a rexompTab's agent pane](assets/screenshots/feature-subagents.png)

- **Pistache keeps watch.** Leave rexomp idle and the screensaver starts; any key brings your screen back.

  ![Pistache asleep on a pile of eaten letters](assets/screenshots/feature-screensaver.png)

## Meet Pistache

Pistache is a Branchiosaurus Rex: half π, half T-rex, all appetite. Leave your screen alone for a while and it eats your letters, never your code. Its arms are too short to push to main, so it lets you do that. *Piii-RAWR!*

---

[Documentation](docs/README.md) · [Releases](https://github.com/Poyoman39/rexomp/releases) · LGPL v3: see [COPYING.LESSER](COPYING.LESSER) and [COPYING](COPYING).
