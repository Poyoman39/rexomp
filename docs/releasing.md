# Releasing

Releases are built on a maintainer's Mac, not on CI. On a fresh Mac you need:

- the Rust targets: `rustup target add x86_64-apple-darwin aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu`;
- zig and cargo-zigbuild, for the Linux builds: `brew install zig`, `cargo install cargo-zigbuild --locked`;
- dist 0.34.0, the version `dist-workspace.toml` pins: `cargo install cargo-dist --version 0.34.0 --locked`;
- Docker (for example Colima), to try the Linux binaries;
- `jq`, and `gh` logged in.

The tag is annotated (`git tag -m`), so a `tag.gpgsign = true` git config signs it instead of failing.

1. Set `since` to the new version on every config key (`crates/rexomp-config/src/schema.rs`) and built-in dashboard template (`crates/rexomp-tui/src/templates.rs`) it adds, so the what's new panel lists them. For a new built-in panel, add it to `BUILTIN_PANELS` with `since` = new version and `revision = 1`. Bump a template's or panel's `revision` whenever its TOML changes, and add a one-line entry to its `changes` table (a `&[(u32, &str)]`) so the agent can port that change to customized copies. See [Updates](updates.md).
2. Pick the release name: English, never reused. Alternate between three families: an adjective and a dinosaur or cat sharing its initial, the initial advancing alphabetically from one such name to the next (Agile Ankylosaurus, Brave Bengal, Cozy Compsognathus, Dapper Devon Rex); a geological period and a mood (Jurassic Nap, Cretaceous Sprint, Triassic Dawn, Permian Purr); a pistachio variant (Salted Pistachio, Roasted Pistachio, Pistachio Gelato, Pistachio Praline). First list previous titles with `gh release list --limit 1000 --json name --jq '.[].name'` to vary the family, find the next initial and never reuse a name.
3. Bump `version` in `Cargo.toml` and set `REXOMP_RELEASE_NAME` in `.cargo/config.toml` to the release name (`rexomp --version` and `rexomp update` print it); for a pre-release, point README's release-candidate install line at the new tag. Run `cargo build`, commit `Release X.Y.Z` (with the name, `since` and README changes) and push to `main`.
4. Write the GitHub release notes to a file, starting with `## What's new in X.Y.Z`.
5. Run `scripts/release.sh X.Y.Z --notes-file <file>` (the version is `[workspace.package]`'s; a version with a `-`, such as `1.0.0-rc.1`, is published as a GitHub pre-release, never "latest", and checked at its own installer URL). It checks the tree, runs clippy, builds the four targets, the installer and the manifest, tags `vX.Y.Z`, creates the GitHub release titled `vX.Y.Z — <Name>` (the name read from `.cargo/config.toml`) with every artifact and checks the installer URL. For a stable release it also regenerates `Formula/rexomp.rb` in [Poyoman39/homebrew-tap](https://github.com/Poyoman39/homebrew-tap) with the new version and sha256s and pushes it to `main`.

## Testing

- Run the installer, `rexomp update` or any update test only with temporary `HOME`, `XDG_CONFIG_HOME` and `CARGO_HOME`. The installer writes its receipt to `$XDG_CONFIG_HOME/rexomp/rexomp-receipt.json` (by default `~/.config/rexomp/`), not under `CARGO_HOME`, so a test run with only a temporary `CARGO_HOME` overwrites your real receipt and stops your own install from updating.
- Rex sets `REX_BLOCK` and `REX_SESSION` in every pane, and `rexomp` acts on that session. When an agent tests Rexomp from a pane of your own session, it should start each command with `unset REX_BLOCK REX_SESSION`, run Rexomp only inside a separate throwaway Rex session (`rex new …`), and set `REX_BLOCK` explicitly to a block of that session when a test needs it. With them unset, a stray `rexomp` call fails with "must run inside Rex" instead of opening tabs in your session.
- A change to startup must hold on every path: a fresh setup, a relaunch while the master runs, a repair after the master pane was closed, and a start that first auto-updates from the previous release (startup then continues in the new binary, not the old one).
