# Triggers

Decided: triggers bring events to the master on their own (`docs/architecture.md` §16.9). They are opt-in: nothing runs until a TOML file enables one, `~/.config/rexomp/triggers/<id>.toml` or `triggers/projects/<project>/<id>.toml` (which replaces the global id), written by agents with `rexomp trigger set|rm`, hot-reloaded by the core and stamped with `v`.

- Built-in sources only: `builtin:github.pr_review` (new reviews and comments by others on the user's open PRs, through `gh` with `timeouts.gh_ms`) and `builtin:notion.assigned` (new tickets in the `issues` plugin's Notion sources, through that plugin, so its token and sources apply). Slack is left out: rexomp has no Slack token.
- The core polls each trigger every `every` (default 2m) and keeps the seen event ids in `$STATE/triggers/<id>.json`; the first poll only records them, so enabling a trigger never floods the inbox.
- Each new event is one inbox message, `kind: "item"`, `from: "trigger:<id>"`, the event URL as `ref`.
- `action = "notify"`: the master reports the event and proposes what to do. `action = "spawn"`: the master opens a rexompTab right away, without asking, from the `brief`, `title` and `type` templates (`{field}` from the event), then tells the user in one line.
- `rexomp trigger list` shows each trigger's last run, last error and seen count. The dashboard source `builtin:triggers` serves the same listing (same code), and the built-in `triggers` template (since 1.6.0, not installed by default) shows it: a row per trigger, its error in the error style, and a one-line explanation of how to add one when there is none.
