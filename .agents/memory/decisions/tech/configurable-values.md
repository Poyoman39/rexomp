# Configurable values

Decided: a value a user could reasonably want to change (refresh delays, cache durations, pane sizes, list lengths, limits) is never hard-coded: it is a key of the TOML config, with today's behaviour as its default, and can be set per project. Internal implementation constants (animation frame rate, buffer sizes) stay in the code. The README's settings reference lists every key with its default.
