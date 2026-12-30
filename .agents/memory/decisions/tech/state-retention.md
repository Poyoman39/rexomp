# State retention

Decided (`docs/architecture.md` §12.5): rexomp removes the state nobody reads any more, so the state dir does not grow without end.

What it removes:

- Wrapped rexompTabs whose `wrapped_at` is more than 30 days old, through the op `RexompTabsPruned`, queued by the core at start and then every 24 h; a removed parent takes its wrapped children with it. `rexomp ls` no longer shows them, and `rexomp wrap --slug` can no longer retry them.
- `inbox/done/` messages older than 30 days, by file mtime (the time they were posted), on the same schedule.
- The user's subagents that ended more than 30 days ago and are closed, with their `subs/<id>/` (task and answer) and their inbox, on the same schedule. The inbox a caller gets its answers in goes when that caller closes.
- The files of a harness's own subagents that its panel lists (`views/<key>.json`): when that panel closes, or a day after their end when another one does.
- The files of the subagent types given to a harness (`native/<harness>-<hash>/`), 30 days after the last launch that used them, when others are written.
- The harness icons of another version of Rex or of their drawing (`$XDG_STATE_HOME/rexomp/icons/`), when new ones are drawn.
- `intents/rejected/`: only the newest 100 are kept.
- `terms/<id>/` dirs 7 days after their `exit` file was written, the next time a term is created. A term with no `exit` file is kept.
- Helper logs (`band.log`, `pr-refresh.log`, `layout.log`, `sync-main.log`, `update.log`): emptied once past 256 KB, before the next run appends.
- A view's done marker: cleared when a pane opens for its key, and again once the view exits.

What it keeps on purpose:

- `masters.json`, which `rexomp resume` reads to find the latest master session.
- The done log (`work/done/`), which is the history of wrapped work.
