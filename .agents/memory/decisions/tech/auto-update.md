# Automatic updates

Decided for rexomp-next (`docs/architecture.md` §20.3): the update check runs only from an interactive `rexomp` or `rexomp master` launch (a TTY and no `REXOMP_ROLE`), at most once per 24 hours, in a detached background child, so the launch never waits. Commands run by agents never check. The new version runs from the next launch, and running cores of an older version restart when idle.

## Superseded: rexomp 0.x

Still how rexomp 0.x works, until the cutover to rexomp-next.

At startup, `rexomp` uses the [`axoupdater`](https://crates.io/crates/axoupdater) crate to install the latest release before doing anything else. It does nothing when it was not installed by the dist installer (for example `cargo run`), or when the install receipt belongs to another copy. An update error prints one line to stderr and never stops rexomp. The new version runs from the next launch.
