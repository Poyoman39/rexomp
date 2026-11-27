# Automatic updates

Decided: at startup, `rexomp` uses the [`axoupdater`](https://crates.io/crates/axoupdater) crate to install the latest release before doing anything else. It does nothing when it was not installed by the dist installer (for example `cargo run`), or when the install receipt belongs to another copy. An update error prints one line to stderr and never stops rexomp. The new version runs from the next launch.
