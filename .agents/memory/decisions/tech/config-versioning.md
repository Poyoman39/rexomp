# Config versioning

Decided for rexomp 1.4: every rexomp config file (global and per-project `config.toml`, dashboard definitions) carries a root key `v`, the rexomp version `major.minor` it was written for. A file without `v` predates versioning.

- Migrations run at load, in memory, so old files keep working; each interactive launch (`rexomp`, `rexomp master`, `rexomp resume`) writes the migrated files back, keeping a `.bak`.
- The repo `.rexomp/config.toml` is migrated in memory only: rexomp never writes repo files.
- State files migrate through the store's schema steps (`store::migrate`), not through `v`.
