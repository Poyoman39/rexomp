# Development

## Dev install

From a checkout, with Rust installed ([rustup](https://rustup.rs)):

```sh
scripts/install-dev.sh              # build this checkout into ~/.local/bin/rexomp
scripts/install-dev.sh --uninstall  # remove it
```

The script tells you which `rexomp` your PATH runs: the dev build when `~/.local/bin` comes before `~/.cargo/bin`, the release otherwise.

## "shadowed by other commands in your PATH"

The release installer prints this warning when another `rexomp` comes first in your PATH, usually a dev install in `~/.local/bin`: `rexomp` keeps running that one. Run `scripts/install-dev.sh --uninstall`, or put `~/.cargo/bin` before `~/.local/bin` in your PATH. `command -v rexomp` shows which one runs.

## Switching between dev and release

- Release → dev: `scripts/install-dev.sh`, with `~/.local/bin` first in your PATH.
- Dev → release: `scripts/install-dev.sh --uninstall`; the release in `~/.cargo/bin` runs again (if you never installed it, run the [install line](../README.md#install)).

Both share the same settings, state and memory.
