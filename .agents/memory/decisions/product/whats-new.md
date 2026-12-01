# What's new after an update

Decided: in rexomp 1.0, new settings and built-in dashboard templates are shown by the dashboard's `whats_new` panel ([`onboarding-updates.md`](onboarding-updates.md)). The last version the user went through is kept as `seen` in `$XDG_CONFIG_HOME/rexomp/setup.toml`. Release notes that are neither a setting nor a template are listed there too (kind `note`), such as the 0.x→1.0 note. While something is new, the master shows a dim display-only line (never a turn), the panel's `r` reads the notes over the dashboard, and `rexomp whats-new` prints them.

## Superseded: rexomp 0.x

After Rexomp updates itself, the next time the preview starts it shows a dismissable message with the old and new versions and the "What's new" section of every release in between, taken from the GitHub releases. The last version shown is kept in `$XDG_STATE_HOME/rexomp/last-version`; a fresh install shows nothing.
