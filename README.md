<p align="center">
  <img src="assets/social-preview.png" alt="Rexomp" width="640">
</p>

<p align="center">
  <b>Your AI dev workspace in the terminal: a master agent per project, workers in their own worktrees, one shared memory.</b>
</p>

<p align="center">
  <a href="https://github.com/Poyoman39/rexomp/releases"><img src="https://img.shields.io/github/v/release/Poyoman39/rexomp?include_prereleases" alt="Release"></a>
  <a href="COPYING.LESSER"><img src="https://img.shields.io/badge/license-LGPL--3.0-blue" alt="License: LGPL v3"></a>
</p>

Rexomp runs on [Rex](https://www.superlogical.com/rex/docs) and [omp](https://github.com/can1357/oh-my-pi). In each project you talk to a master agent; it spawns workers, each in its own git worktree and Rex tab, keeps the project's memory, and wraps them up when they are done. A dashboard beside the master and a Work pane in each worker tab show where everything stands, and both are yours to reshape.

## Install

Stable release (until 1.0.0 is out, this is still rexomp 0.x):

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Poyoman39/rexomp/releases/latest/download/rexomp-installer.sh | sh
```

Release candidate, from its tag:

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Poyoman39/rexomp/releases/download/v1.0.0-rc.2/rexomp-installer.sh | sh
```

The installer puts `rexomp` in `~/.cargo/bin`, and also installs omp if it is missing, and Rex on Linux. From 1.0.0-rc.2 on, every launch checks for a new release in the background, never making you wait, and the new version runs from the next launch: a release candidate follows later candidates, a stable install stays on stable releases. 1.0.0-rc.1 itself does not update: install the next candidate with its own line. See [Updates](docs/updates.md), including how to turn it off (`update.auto = false` or `REXOMP_NO_UPDATE=1`).

### Dev install

From a checkout, with Rust installed ([rustup](https://rustup.rs)):

```sh
scripts/install-dev.sh              # build this checkout into ~/.local/bin/rexomp
scripts/install-dev.sh --uninstall  # remove it
```

The script tells you which `rexomp` your PATH runs: the dev build when `~/.local/bin` comes before `~/.cargo/bin`, the release otherwise.

### "shadowed by other commands in your PATH"

The release installer prints this warning when another `rexomp` comes first in your PATH, usually a dev install in `~/.local/bin`: `rexomp` keeps running that one. Run `scripts/install-dev.sh --uninstall`, or put `~/.cargo/bin` before `~/.local/bin` in your PATH. `command -v rexomp` shows which one runs.

### Switching between dev and release

- Release → dev: `scripts/install-dev.sh`, with `~/.local/bin` first in your PATH.
- Dev → release: `scripts/install-dev.sh --uninstall`; the release in `~/.cargo/bin` runs again (if you never installed it, run an install line above).

Both share the same settings, state and memory.

## Quick start

1. Open a Rex terminal and `cd` into your git repository.
2. Run `rexomp`: a master agent opens with its dashboard.
3. Ask it for work (`/rx-spawn`), talk to a worker in its tab, and `/rx-wrap` when it is done. `/rx-config` changes settings, `/rx-dashboard` reshapes the dashboard.

Settings, project scripts, plugins, the dashboard and where the memory lives: [Configuration](docs/configuration.md).

## Coming from 0.x

- 0.x installs move to 1.0.0 by themselves once it is released. The first 1.0 launch goes through onboarding (settings and dashboard templates), as a fresh install does, and 0.x commands run their 1.0 equivalent or say what replaces them ([Updates](docs/updates.md)).
- `~/.config/rexomp/config.toml` is shared: settings only 0.x used (`notion`, `assistant`, `screensaver`, `work`, `preview`, `run`, `github`, `templates`, `prompts`, `worktree.init`, `worktree.init_pane_percent`, `ui.main_tab_prefix`) are kept and ignored with a note. The repository's `.rexomp.toml` is no longer read; ask `/rx-config` to set those values.
- `rexomp import rexomp09` turns the worktrees 0.x tagged into workers; `rexomp import eclips` brings over an eclips project.

## Meet Pistache

Pistache is a Branchiosaurus Rex: half π, half T-rex, all appetite. Leave your screen alone for a while and it eats your letters, never your code. Its arms are too short to push to main, so it lets you do that. *Piii-RAWR!*

---

[Documentation](docs/README.md) · [Releases](https://github.com/Poyoman39/rexomp/releases) · LGPL v3: see [COPYING.LESSER](COPYING.LESSER) and [COPYING](COPYING).
