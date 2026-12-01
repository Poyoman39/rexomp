# Feature `since` versions

Decided: every config key and every built-in dashboard template carries the `since` version that introduced it; there is no per-release list of new features. `$XDG_CONFIG_HOME/rexomp/setup.toml` keeps `seen`, the last version the user went through (finished or skipped), and `done`, the steps finished in the run in progress. A feature is new when its `since` is greater than `seen` and not greater than the running version, compared with the `semver` crate (`docs/architecture.md` §19).
