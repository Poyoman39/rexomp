# Automatic updates

Decided for rexomp 1.0 (`docs/architecture.md` §20.3, phase 8b): an interactive `rexomp`, `rexomp master` or `rexomp resume` launch (a TTY and no `REXOMP_ROLE`) never waits on the network. It reads the install receipt, then starts a detached `rexomp update --background` on every launch, like 0.x, unless one still runs (one at a time); it installs through axoupdater; the new version runs from the next launch. A pre-release follows pre-releases (rc.2, rc.3, then the final release), a release follows releases only, and nothing older or equal is ever installed. Without a receipt there is no auto-update (`rexomp update` explains); a receipt for another copy is warned about once. `update.auto = false` or `REXOMP_NO_UPDATE=1` turns it off. Commands run by agents never check.

rexomp 0.16's updater installs 1.0 and re-runs the same command line with `REXOMP_UPDATED=1`, so 1.0 accepts every 0.x command line: the equivalent command, or one line saying what replaces it.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

At startup, `rexomp` uses the [`axoupdater`](https://crates.io/crates/axoupdater) crate to install the latest release before doing anything else. It does nothing when it was not installed by the dist installer (for example `cargo run`), or when the install receipt belongs to another copy. An update error prints one line to stderr and never stops rexomp. The new version runs from the next launch.
