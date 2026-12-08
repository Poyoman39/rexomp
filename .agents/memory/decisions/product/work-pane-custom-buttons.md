# Custom Work pane buttons

Decided for rexomp 1.x: the user adds Work pane buttons through the dashboard layers (`dashboard.toml` or `projects/<project>.toml`), with the `"..."` placeholder in `[panels.work_buttons] buttons`: `"..."` stands for the lower layers' array in place, so the built-in buttons stay and the new ones come after them (before the pinned tasks). Same fields, actions and templates as the built-in buttons.

- The placeholder works in any array of the merge; an array without it still replaces the lower one whole.
- A button the layer adds whose `key` an inherited button already uses is refused at load, with an error naming the file and line (`dashboard check` fails, nothing is applied). Duplicate keys inside one layer (the built-in `p` buttons) stay allowed.
- Agents other than the dashboard agent hand the request to it (`rexomp dashboard edit`, `/rx-dashboard`).

Rejected: a `work.buttons` key in rexomp's `config.toml`, because it adds a second way to define dashboard buttons.
