# Releasing

Releases are built on a maintainer's Mac, not on CI. You need Rust with the targets `x86_64-apple-darwin`, `aarch64-unknown-linux-gnu` and `x86_64-unknown-linux-gnu` (`rustup target add …`), `dist`, `zig` and `cargo-zigbuild` for the Linux builds, Docker (for example Colima) to try the Linux binaries, and `gh` logged in.

1. Bump `version` in `Cargo.toml`, run `cargo build`, commit `Release X.Y.Z` and push to `main`.
2. Write the release notes to a file, starting with `## What's new in X.Y.Z`.
3. Run `scripts/release.sh X.Y.Z --notes-file <file>` (the version is `[workspace.package]`'s; a version with a `-`, such as `1.0.0-rc.1`, is published as a GitHub pre-release, never "latest", and checked at its own installer URL). It checks the tree, runs clippy, builds the four targets, the installer and the manifest, tags `vX.Y.Z`, creates the GitHub release with every artifact and checks the installer URL.

## Testing

- Run the installer, `rexomp update` or any update test only with temporary `HOME`, `XDG_CONFIG_HOME` and `CARGO_HOME`. The installer writes its receipt to `$XDG_CONFIG_HOME/rexomp/rexomp-receipt.json` (by default `~/.config/rexomp/`), not under `CARGO_HOME`, so a test run with only a temporary `CARGO_HOME` overwrites your real receipt and stops your own install from updating.
- Rex sets `REX_BLOCK` and `REX_SESSION` in every pane, and `rexomp` acts on that session. When an agent tests Rexomp from a pane of your own session, it should start each command with `unset REX_BLOCK REX_SESSION`, run Rexomp only inside a separate throwaway Rex session (`rex new …`), and set `REX_BLOCK` explicitly to a block of that session when a test needs it. With them unset, a stray `rexomp` call fails with "must run inside Rex" instead of opening tabs in your session.
- A change to startup must hold on every path: a fresh setup, a relaunch while the director runs, a repair after the director pane was closed, and a start that first auto-updates from the previous release (startup then continues in the new binary, not the old one).
