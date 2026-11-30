# Language

Decided: Rust, edition 2024, as a Cargo workspace (`docs/architecture.md` §11): the pure domain, the protocol types, the store, memory and config, the ports (Rex, git, gh, omp), the plugin host, the core, the client and the TUI are separate library crates, used by one binary. A test reading `cargo metadata` enforces which crate may depend on which. The toolchain is pinned in `rust-toolchain.toml`. Until the cutover (§21), the shipping `rexomp` package keeps its code in `src/` and the new crates build the `rexomp-next` binary.

Supersedes: "Rust, edition 2024, as a single binary crate named `rexomp`".
