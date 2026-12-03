# Dashboard as Rex panes

Decided for rexomp 1.13: the master tab shows its dashboard as several Rex panes stacked on top of the right column, in place of the single dashboard band. Each pane runs `rexomp dashboard run --view master --panel <id>…`, drawn bare: the Rex pane header is its title. For everyone, with no setting and no fallback to the single band. The rexompTab Work pane stays one band.

- The grouping is data: `[views.master] panes = [["system_stats", "actions", "triggers"], "issues", "worktrees"]`. A string is one panel alone in its pane, labeled with its title (else its id), sharing the height left unless its `height.max` is a number. An array stacks panels in one pane labeled "Overview", as high as their rows plus about 4 rows of Rex chrome, unless one has `height.fill`.
- Without `panes`, each panel of the view's layout gets its own pane; no migration writes `panes` into existing files. A layer that sets `layouts` without `panes` drops the `panes` of the layers below. `dashboard check` rejects unknown panel ids in `panes`.
- The view header is not drawn in these panes (only a definition or config warning is). The built-in default moves it into a `status` panel (project, core health banner, held pings with `i deliver`, active count) at the top of its "Overview" pane.
- Heights are measured at master start from the cached source data; panes are reclaimed by key (`band-<block>-<index>-<panels>`) and their rows, else every dashboard pane of the master closes and the stack opens again. Changes to `panes` apply at the next master start.
- Known limits kept: Tab moves focus only inside one pane, digit numbering restarts in each pane, the Rex labels do not follow later title changes.
- Installing a template adds its panels to `panes`: `actions` and `triggers` join the first Overview group (array entry), the others go after `active`.
