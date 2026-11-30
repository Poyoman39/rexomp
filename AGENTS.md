# rexomp

The project memory lives in [`.agents/memory/`](.agents/memory/README.md). Read its README before working on the project.

Update it in the same change whenever a decision is made or changed, a requirement is added or dropped, or an open question is answered: one idea per file, and keep the README layout in sync. Keep it factual and public: no personal information.

## Testing

- Test hook: `REXOMP_TEST_AGENT_CMD='bash --noprofile --norc'` makes rexomp-next's agent panes (master, workers, ask) run that command with `sh -c` instead of omp, and child panes inherit it, so layouts, spawn, init and wrap can be exercised without a model. Not a user setting.
