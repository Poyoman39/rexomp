# What's new after an update

Decided: in rexomp 1.0, new settings and built-in dashboard templates are shown by the dashboard's `whats_new` panel ([`onboarding-updates.md`](onboarding-updates.md)). The last version the user went through is kept as `seen` in `$XDG_CONFIG_HOME/rexomp/setup.toml`. While something is new, the master shows a dim display-only line (never a turn), and `rexomp whats-new` prints the list in a terminal.

## Superseded: rexomp 0.x

After Rexomp updates itself, the next time the preview starts it shows a dismissable message with the old and new versions and the "What's new" section of every release in between, taken from the GitHub releases. The last version shown is kept in `$XDG_STATE_HOME/rexomp/last-version`; a fresh install shows nothing.
