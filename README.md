<p align="center">
  <img src="assets/social-preview.png" alt="Rexomp" width="640">
</p>

<p align="center">
  <b>Your AI dev workspace in the terminal: tickets, worktrees and agents, side by side.</b>
</p>

<p align="center">
  <a href="https://github.com/Poyoman39/rexomp/releases/latest"><img src="https://img.shields.io/github/v/release/Poyoman39/rexomp" alt="Latest release"></a>
  <a href="COPYING.LESSER"><img src="https://img.shields.io/badge/license-LGPL--3.0-blue" alt="License: LGPL v3"></a>
</p>

## Install

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Poyoman39/rexomp/releases/latest/download/rexomp-installer.sh | sh
```

The installer also installs [omp](https://github.com/can1357/oh-my-pi) if it is missing, installs [Rex](https://www.superlogical.com/rex/docs) on Linux or gives its download link on macOS, and recommends [Ardia](https://ardia.dev) for features that need a browser.

## What it looks like

![The main tab: the director agent on the left, your tickets and worktrees on the right](assets/screenshots/main-tab.png)
*The main tab: talk to the director on the left, pick a ticket or a worktree on the right.*

![A worktree tab: an agent working on its task, with a live summary of the work](assets/screenshots/worktree-tab.png)
*A worktree tab: one agent on one task, and a live summary of its progress.*

## What it does

- **Start work from a ticket in one click.** Your Notion tickets are listed next to your worktrees; `Start work` creates a branch and gets going. → [Notion](docs/notion.md)
- **One tab and one agent per piece of work.** Each worktree opens in its own tab with its own AI agent, so tasks never get mixed up. → [Worktrees](docs/worktrees.md)
- **See where each task stands.** The `Work` pane shows the agent's todo list, the latest commits, the changed files and the pull request, live. → [The Work pane](docs/worktrees.md#the-work-pane)
- **Your project's tasks one key away.** Run the dev server or the tests with a click or a number key. → [Tasks](docs/worktrees.md#tasks)
- **An assistant that prepares fixes ahead.** New tickets and Slack mentions can start a prepared worktree; you review before anything leaves your machine. → [Assistant](docs/assistant.md)
- **Mouse or keyboard, your choice.** Everything clickable is reachable with `Tab`, the arrows and `Enter`. → [Configuration](docs/configuration.md#keyboard)
- **Keeps itself up to date.** Rexomp updates when it starts; `rexomp update` does it right now. → [Commands](docs/configuration.md#commands)

## Quick start

1. Install Rexomp with the line above.
2. Open a Rex terminal and `cd` into your git repository.
3. Run `rexomp`.

The first start helps you connect Notion. You can skip it and add it later with `rexomp setup`.

## Meet Pistache

Pistache is a Branchiosaurus Rex: half π, half T-rex, all appetite. Leave your screen alone for a while and it eats your letters, never your code. Its arms are too short to push to main, so it lets you do that. *Piii-RAWR!*

---

[Documentation](docs/README.md) · [Releases](https://github.com/Poyoman39/rexomp/releases) · LGPL v3: see [COPYING.LESSER](COPYING.LESSER) and [COPYING](COPYING).
