# Dashboard template upgrade

Decided: installed built-in dashboard templates upgrade themselves. Each template has a `revision`, bumped whenever its TOML changes; installing one records `[templates] <name> = <revision>` in the global `dashboard.toml`. A template is installed when all its panel ids exist in the effective definition, and outdated when its recorded revision (missing = 0) is below the built-in one.

At master launch, outdated templates open the dashboard agent beside the master. It merges each new fragment into the staged `dashboard.toml` keeping the user's customizations, updates `[templates]`, runs `dashboard check` and `dashboard apply` (`dashboard undo` restores the previous file), and never asks the user. What's new lists the upgraded templates under Upgraded templates until dismissed. A template it cannot upgrade stays untouched, posts one inbox item to the master, and is retried at the next launch.
