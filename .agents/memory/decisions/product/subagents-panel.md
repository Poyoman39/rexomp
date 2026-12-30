# Panel of subagents

Decided: once a subagent is defined, one panel lists the user's subagents and the harness's native ones together, with their state, model, effort, tokens, cost and time. A sub's own pane is shown only on demand. `ui.subagent_view` chooses: `auto` (default), `panel` or `panes`.

- Why: up to 5 real agents beside the caller, each in its pane, would leave no room for the one the user talks to.
- Each subagent is a two-line card with the icon of its harness, a look the user chose from a mock. One-line rows stay for a panel too low for all the cards, so that more of them show.
- The first line of a card is the subagent's title, not the name of its definition: with several of one definition, `task`, `task`, `scout` told nothing. The caller gives it (`--title`, its prompt asks for three to six words in the user's language); without one, rexomp makes it from the first line of the task, so that a new sub always has one. The name moves to the second line and is the last to go there. The pane, `rexomp sub ls`, the stop question and the ping use the title too.
- The closed subagents are below the open ones, after a thin `N closed` line: among many, the ones still open were lost. Open means that it runs, or that its pane still exists. A closed sub has no button, since `rexomp sub show` and `sub open` fail without a pane; a native one keeps View, which reads its transcript.
- The icons are drawn on the user's machine from the glyphs of their Rex.app and never committed or shipped: they belong to Rex and the brands. Without them, a colored symbol.
- The panel comes and goes by itself: it opens with the first subagent and closes 15 s after nothing runs, together with a finished sub that shows below it (until 1.63.1, only 15 s after that one was gone, which made the user wait twice). A native view that shows keeps it open. One subagent shows at a time, in the same place, so the layout does not move.
- `auto` is the panel only when a subagent is enabled. Without one, each native subagent keeps its own pane, as before ([`subagent-panes.md`](../tech/subagent-panes.md)); `panes` keeps that with subs too.
