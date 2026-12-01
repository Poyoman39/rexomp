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

## Install the release candidate

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Poyoman39/rexomp/releases/download/v1.0.0-rc.1/rexomp-installer.sh | sh
```

1.0.0-rc.1 is a pre-release: it does not update itself, and rexomp 0.x installs keep updating within 0.x. Install a later candidate with its own line. The installer also installs omp if it is missing, and Rex on Linux.

## Quick start

1. Open a Rex terminal and `cd` into your git repository.
2. Run `rexomp`: a master agent opens with its dashboard.
3. Ask it for work (`/rx-spawn`), talk to a worker in its tab, and `/rx-wrap` when it is done. `/rx-config` changes settings, `/rx-dashboard` reshapes the dashboard.

## Meet Pistache

Pistache is a Branchiosaurus Rex: half π, half T-rex, all appetite. Leave your screen alone for a while and it eats your letters, never your code. Its arms are too short to push to main, so it lets you do that. *Piii-RAWR!*

---

[Documentation](docs/README.md) · [Releases](https://github.com/Poyoman39/rexomp/releases) · LGPL v3: see [COPYING.LESSER](COPYING.LESSER) and [COPYING](COPYING).
