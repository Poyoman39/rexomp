# Releasing

Releases are built on a maintainer's Mac, not on CI. You need Rust with the targets `x86_64-apple-darwin`, `aarch64-unknown-linux-gnu` and `x86_64-unknown-linux-gnu` (`rustup target add …`), `dist`, `zig` and `cargo-zigbuild` for the Linux builds, Docker (for example Colima) to try the Linux binaries, and `gh` logged in.

1. Bump `version` in `Cargo.toml`, run `cargo build`, commit `Release X.Y.Z` and push to `main`.
2. Write the release notes to a file, starting with `## What's new in X.Y.Z`.
3. Run `scripts/release.sh X.Y.Z --notes-file <file>`. It checks the tree, runs clippy, builds the four targets, the installer and the manifest, tags `vX.Y.Z`, creates the GitHub release with every artifact and checks the installer URL.
