# Configurable values

Decided: a value a user could reasonably want to change (refresh delays, cache durations, pane sizes, list lengths, limits) is never hard-coded: it is a key of the TOML config, with today's behaviour as its default, and can be set per project. Internal implementation constants (animation frame rate, buffer sizes) stay in the code. Every key has its default in `crates/rexomp-config/src/defaults.toml` and its `since` version in the schema; `rexomp config show --origin` prints the values in effect and their layer.
